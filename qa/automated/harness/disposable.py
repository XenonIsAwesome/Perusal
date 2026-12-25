"""A throwaway request of perusal-corpus for the workflows that post: made by the corpus's own
`scripts/corpus.py activity disposable`, closed and its branches deleted when the test ends. Nothing is ever posted on
a numbered request of the corpus.

On GitHub an earlier disposable request whose branch still exists is reopened and used again, so that runs do not pile
up requests where the branches cannot be deleted (some proxies refuse it)."""

import json
import os
import re
import shutil
import ssl
import subprocess
import sys
import urllib.parse
import urllib.request


class DisposableError(Exception):
    pass


class Disposable:
    def __init__(self, forge, corpus, directory):
        """`directory` is scratch space: `corpus.py` writes its build next to its scripts, so they are copied."""
        self.forge = forge
        if forge.name == "github" and self._reopen():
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

    def _gh(self, *args):
        return subprocess.run(["gh", "api", *args], capture_output=True, text=True,
                              env=dict(os.environ, GH_TOKEN=self.forge.token))

    def _reopen(self):
        listed = self._gh(f"repos/{self.forge.project}/pulls?state=all&per_page=100&sort=created&direction=desc")
        if listed.returncode:
            return False
        for pr in json.loads(listed.stdout):
            found = re.fullmatch(r"qa: disposable request (tmp-\d+)", pr["title"])
            if not found or pr.get("merged_at"):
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
        base = self.forge.repo_url.split("/" + self.forge.project)[0]
        api = f"{base}/api/v4/projects/{urllib.parse.quote(self.forge.project, safe='')}"
        context = ssl.create_default_context(cafile=os.environ.get("PERUSAL_CA_FILE"))

        def call(method, path, data=None):
            request = urllib.request.Request(f"{api}{path}", method=method,
                                             data=json.dumps(data).encode() if data else None,
                                             headers={"PRIVATE-TOKEN": self.forge.token,
                                                      "Content-Type": "application/json"})
            urllib.request.urlopen(request, timeout=60, context=context).close()

        call("PUT", f"/merge_requests/{self.number}", {"state_event": "close"})
        for branch in self.branches:
            call("DELETE", f"/repository/branches/{urllib.parse.quote(branch, safe='')}")
