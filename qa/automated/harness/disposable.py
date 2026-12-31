"""A throwaway request of perusal-corpus for the workflows that post: made by the corpus's own
`scripts/corpus.py activity disposable`, closed and its branches deleted when the test ends. Nothing is ever posted on
a numbered request of the corpus.

On GitHub an earlier disposable request whose branch still exists is reopened and used again, so that runs do not pile
up requests where the branches cannot be deleted (some proxies refuse it)."""

import base64
import json
import os
import re
import shutil
import ssl
import subprocess
import sys
import time
import urllib.parse
import urllib.request

# a file of the default branch long enough to have lines far from a change
MOVED = "_moved.py"


class DisposableError(Exception):
    pass


class Disposable:
    def __init__(self, forge, corpus, directory, fresh=False):
        """`directory` is scratch space: `corpus.py` writes its build next to its scripts, so they are copied."""
        self.forge = forge
        if forge.name == "github" and not fresh and self._reopen():
            return
        source = corpus.checkout()
        for name in ("scripts", "fixtures"):
            shutil.copytree(os.path.join(source, name), os.path.join(directory, name), dirs_exist_ok=True)
        shutil.copy(os.path.join(source, "refs.lock"), directory)
        command = [sys.executable, "-B", os.path.join(directory, "scripts", "corpus.py"), "--forge", forge.name]
        if forge.name == "github":
            command += ["--repo", forge.project]
        done = subprocess.run([*command, "activity", "disposable"], capture_output=True, text=True, timeout=600)
        found = re.search(r"(tmp-\d+): (\S+?/(\d+))\s*$", done.stdout)
        if done.returncode or not found:
            raise DisposableError(f"corpus.py activity disposable failed: {done.stderr.strip() or done.stdout}")
        self._adopt(found.group(1), found.group(2), int(found.group(3)))
        if forge.name == "gitlab":
            self._await_ref()

    def _await_ref(self):
        """GitLab publishes a new request's git ref a moment after the request itself; opening it before that fails."""
        ref = f"refs/merge-requests/{self.number}/head"
        credentials = base64.b64encode(f"oauth2:{self.forge.token}".encode()).decode()
        env = dict(os.environ, GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0="http.extraHeader",
                   GIT_CONFIG_VALUE_0=f"Authorization: Basic {credentials}")
        if os.environ.get("PERUSAL_CA_FILE"):
            env["GIT_SSL_CAINFO"] = os.environ["PERUSAL_CA_FILE"]
        for _ in range(60):
            listed = subprocess.run(["git", "ls-remote", f"{self.forge.repo_url}.git", ref], env=env,
                                    capture_output=True, text=True, timeout=60)
            if listed.stdout.strip():
                return
            time.sleep(2)
        raise DisposableError(f"{self.url} has no {ref} after two minutes")

    def _gh(self, *args):
        return subprocess.run(["gh", "api", *args], capture_output=True, text=True,
                              env=dict(os.environ, GH_TOKEN=self.forge.token))

    def _reopen(self):
        listed = self._gh(f"repos/{self.forge.project}/pulls?state=all&per_page=100&sort=created&direction=desc")
        if listed.returncode:
            return False
        me = self._gh("user", "--jq", ".login")
        if me.returncode:
            return False
        for pr in json.loads(listed.stdout):
            found = re.fullmatch(r"qa: disposable request (tmp-\d+)", pr["title"])
            if not found or pr.get("merged_at") or not _ours(pr, found.group(1), me.stdout.strip(),
                                                            self.forge.project):
                continue
            if pr["state"] != "open" and self._gh("-X", "PATCH", f"repos/{self.forge.project}/pulls/{pr['number']}",
                                                  "-f", "state=open").returncode:
                continue  # its branch is gone
            self._adopt(found.group(1), pr["html_url"], pr["number"])
            return True
        return False

    def _adopt(self, slug, url, number):
        self.slug, self.url, self.number = slug, url, number
        self.branches = [f"corpus/pr/{slug}", f"corpus/base/{slug}"]

    def push(self, env, directory, change):
        """Clones the request's head branch into `directory`, lets `change(repo)` edit it, commits, pushes, and waits
        until the host shows the new head."""
        shutil.rmtree(directory, ignore_errors=True)
        env = dict(env, GIT_AUTHOR_NAME="QA", GIT_AUTHOR_EMAIL="qa@example.com", GIT_COMMITTER_NAME="QA",
                   GIT_COMMITTER_EMAIL="qa@example.com")

        def git(*args, cwd=directory):
            return subprocess.run(["git", *args], cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout

        git("clone", "--quiet", "--single-branch", "--branch", self.branches[0], f"{self.forge.repo_url}.git",
            directory, cwd=None)
        if change(directory, git) is False:
            return
        git("commit", "--quiet", "-am", "qa: change the disposable request")
        git("push", "--quiet", "origin", f"HEAD:{self.branches[0]}")
        head = git("rev-parse", "HEAD").strip()
        for _ in range(60):
            if self.head() == head:
                return
            time.sleep(2)
        raise DisposableError(f"{self.url} does not show the pushed head {head[:12]}")

    def rename(self, env, directory):
        """Makes the request also rename a file of the default branch and change a line near its end, once."""

        def change(repo, git):
            files = git("ls-files", "*.py").split()
            if any(f.endswith(MOVED) for f in files):
                return False
            longest = max(files, key=lambda f: _lines(os.path.join(repo, f)))
            new = longest[:-3] + MOVED
            git("mv", longest, new)
            _mark(os.path.join(repo, new), _lines(os.path.join(repo, new)) - 3)

        self.push(env, directory, change)

    def change_line(self, env, directory, path, number):
        """Changes line `number` of `path` on the request's head."""
        self.push(env, directory, lambda repo, git: _mark(os.path.join(repo, path), number))

    def _info(self):
        if self.forge.name == "github":
            done = self._gh(f"repos/{self.forge.project}/pulls/{self.number}")
            if done.returncode:
                raise DisposableError(done.stderr.strip()[:200])
            return json.loads(done.stdout)
        return self._call("GET", f"/merge_requests/{self.number}")

    def head(self):
        info = self._info()
        if self.forge.name == "github":
            return info["head"]["sha"]
        return (info.get("diff_refs") or {}).get("head_sha")

    def commit_status(self, state):
        """Sets a check on the head of a GitLab request, as a CI system outside GitLab's own would."""
        self._call("POST", f"/statuses/{self.head()}", {"state": state, "name": "qa/manual"})

    def file_comment(self, path, old_path, body):
        """A comment on a whole file, as the web page's comment icon in the file header makes it."""
        info = self._info()
        if self.forge.name == "github":
            done = self._gh(f"repos/{self.forge.project}/pulls/{self.number}/comments", "-f", f"body={body}",
                            "-f", f"commit_id={info['head']['sha']}", "-f", f"path={path}", "-f", "subject_type=file")
            if done.returncode:
                raise DisposableError(done.stderr.strip()[:200])
            return
        position = dict(info["diff_refs"], position_type="file", new_path=path, old_path=old_path)
        self._call("POST", f"/merge_requests/{self.number}/discussions", {"body": body, "position": position})

    def _call(self, method, path, data=None):
        """One call of the GitLab API, below the project."""
        base = self.forge.repo_url.split("/" + self.forge.project)[0]
        api = f"{base}/api/v4/projects/{urllib.parse.quote(self.forge.project, safe='')}"
        context = ssl.create_default_context(cafile=os.environ.get("PERUSAL_CA_FILE"))
        request = urllib.request.Request(f"{api}{path}", method=method,
                                         data=json.dumps(data).encode() if data else None,
                                         headers={"PRIVATE-TOKEN": self.forge.token,
                                                  "Content-Type": "application/json"})
        with urllib.request.urlopen(request, timeout=60, context=context) as got:
            body = got.read()
        return json.loads(body) if body else None

    def close(self):
        """Best effort: what cannot be removed is reported, not raised, so the test's own result stands."""
        try:
            if self.forge.name == "github":
                self._github()
            else:
                self._gitlab()
        except Exception as error:
            print(f"could not remove {self.url}: {type(error).__name__}: {error}", file=sys.stderr)

    def _github(self):
        repo = f"repos/{self.forge.project}"
        closed = self._gh("-X", "PATCH", f"{repo}/pulls/{self.number}", "-f", "state=closed")
        if closed.returncode:
            raise DisposableError(closed.stderr.strip()[:200])
        for branch in self.branches:
            done = self._gh("-X", "DELETE", f"{repo}/git/refs/heads/{branch}")
            if done.returncode:
                print(f"left the branch {branch}: {done.stderr.strip()[:200]}", file=sys.stderr)

    def _gitlab(self):
        self._call("PUT", f"/merge_requests/{self.number}", {"state_event": "close"})
        for branch in self.branches:
            self._call("DELETE", f"/repository/branches/{urllib.parse.quote(branch, safe='')}")


def _ours(pr, slug, me, project):
    """A title anyone can give a request: only one this token's user opened, from this repository's own branch, may be
    posted on."""
    head = pr.get("head") or {}
    return ((pr.get("user") or {}).get("login") == me and head.get("ref") == f"corpus/pr/{slug}"
            and (head.get("repo") or {}).get("full_name") == project)


def _lines(path):
    with open(path, errors="replace") as handle:
        return sum(1 for _ in handle)


def _mark(path, number):
    with open(path) as handle:
        lines = handle.read().split("\n")
    lines[number - 1] += "  # qa"
    with open(path, "w") as handle:
        handle.write("\n".join(lines))
