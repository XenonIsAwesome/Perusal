"""The building blocks a workflow test is written with. A test is a function taking a `Context`:

    ctx.terminal(step, label, argv)  record a command (terminal and hybrid workflows)
    with ctx.app(...) as app:        start the desktop app (gui and hybrid workflows)
        ctx.screenshot(app, step, label)
    ctx.cli(*args)                   unrecorded `perusal-cli`, for setting up and checking state (any type)
    ctx.corpus_clone()               a clone of the local fixture
    ctx.url(n)                       corpus request #n on the selected forge (only with `forge=True`)
    ctx.check(condition, message)

`step` is the number of the step in `qa/catalogue.md`; it names the files.
"""

import json
import os
import re
import subprocess
import sys
from dataclasses import dataclass
from urllib.parse import urlsplit

import pixels

from . import gui, terminal

# Settings of the person running the harness that must not leak into a test.
DROPPED = ("PERUSAL_", "GH_TOKEN", "GITHUB_TOKEN", "GLAB_TOKEN", "WAYLAND_DISPLAY", "DISPLAY", "PAGER")


class CheckFailed(Exception):
    pass


@dataclass(frozen=True)
class Test:
    workflow: str
    run: object
    forge: bool  # needs the selected forge (GitHub or GitLab)
    summary: str


TESTS = {}


def workflow(ident, forge=False):
    """Registers the decorated function as the test of catalogue workflow `ident`."""

    def register(function):
        if ident in TESTS:
            raise ValueError(f"two tests for {ident}")
        TESTS[ident] = Test(ident, function, forge, (function.__doc__ or "").strip())
        return function

    return register


def label_slug(label):
    return re.sub(r"[^a-z0-9]+", "-", label.lower()).strip("-")[:50]


class Context:
    def __init__(self, info, results, sandbox, bin_dir, corpus, forge=None):
        self.info = info  # the catalogue's Workflow
        self.results = results
        self.sandbox = sandbox
        self.bin_dir = bin_dir
        self.corpus = corpus
        self.forge = forge
        self.artifacts = []
        self._counts = {}
        self._desktop = None
        self._apps = []
        self._signed_in = False
        self.notes = []
        self.spots = {}
        self.opened = os.path.join(sandbox, "opened.txt")  # what the app asked the browser to open
        self.env = self._environment()

    def _environment(self):
        env = {k: v for k, v in os.environ.items() if not k.startswith(DROPPED)}
        for name in ("home", "data", "config", "perusal", "cwd", "runtime"):
            os.makedirs(os.path.join(self.sandbox, name), mode=0o700, exist_ok=True)
        env.update(
            HOME=os.path.join(self.sandbox, "home"),
            XDG_DATA_HOME=os.path.join(self.sandbox, "data"),
            XDG_CONFIG_HOME=os.path.join(self.sandbox, "config"),
            XDG_RUNTIME_DIR=os.path.join(self.sandbox, "runtime"),
            PERUSAL_HOME=os.path.join(self.sandbox, "perusal"),
            PERUSAL_NO_KEYRING="1",
            PATH=f"{self.bin_dir}{os.pathsep}{env.get('PATH', '')}",
            TERM="xterm-256color",
            LANG="C.UTF-8",
            LC_ALL="C.UTF-8",
            PAGER="cat",
        )
        if self.forge:
            env["PERUSAL_TOKEN"] = self.forge.token
            self._git_credentials(env)
            if self.forge.name == "gitlab" and os.environ.get("PERUSAL_CA_FILE"):
                env["PERUSAL_CA_FILE"] = os.environ["PERUSAL_CA_FILE"]
        return env

    def _git_credentials(self, env):
        """Lets git fetch a private corpus project: the sandboxed HOME has none of the user's credential helpers. The
        helper reads the token from the environment, so it is never written to disk."""
        key = f"credential.{'/'.join(self.forge.repo_url.split('/')[:3])}.helper"
        helper = '!f(){ echo username=oauth2; echo "password=$PERUSAL_QA_TOKEN"; };f'
        env["PERUSAL_QA_TOKEN"] = self.forge.token
        subprocess.run(["git", "config", "--file", os.path.join(env["HOME"], ".gitconfig"), key, helper], check=True)

    # ------------------------------------------------------------------------------------- shared

    @property
    def secrets(self):
        return self.forge.secrets if self.forge else []

    def check(self, condition, message):
        if not condition:
            raise CheckFailed(terminal.redact(message, self.secrets))

    def url(self, request):
        self.check(self.forge is not None, "this test is not registered with forge=True")
        return self.forge.request_url(request)

    def corpus_clone(self, name="corpus"):
        return self.corpus.clone(os.path.join(self.sandbox, name))

    def cli(self, *args, cwd=None, expect_exit=0, timeout=120, stdin=None):
        """Runs `perusal-cli` without recording it and returns its standard output."""
        done = subprocess.run(["perusal-cli", *args], capture_output=True, text=True, env=self.env, input=stdin,
                              cwd=cwd or os.path.join(self.sandbox, "cwd"), timeout=timeout,
                              executable=os.path.join(self.bin_dir, "perusal-cli"))
        self.check(done.returncode == expect_exit,
                   f"perusal-cli {' '.join(args)}: exit {done.returncode}, expected {expect_exit}: {done.stderr}")
        return done.stdout

    def cli_json(self, *args, **kwargs):
        return json.loads(self.cli(*args, "--json", **kwargs))["data"]

    def _stem(self, step, label):
        self.check(1 <= step <= self.info.steps,
                   f"{self.info.id} has no step {step} (it has {self.info.steps})")
        self._counts[step] = self._counts.get(step, 0) + 1
        os.makedirs(self.results, exist_ok=True)
        return os.path.join(self.results, f"step{step:02}-{self._counts[step]:02}-{label_slug(label)}")

    def _allow(self, kind):
        self.check(self.info.type in (kind, "hybrid"),
                   f"{self.info.id} is a {self.info.type} workflow: it cannot record {kind} output")

    # ----------------------------------------------------------------------------------- terminal

    def terminal(self, step, label, argv, cwd=None, expect_exit=0, expect=(), timeout=120):
        """Records `argv`, then checks its exit code and that every regular expression of `expect` is in its output."""
        self._allow("terminal")
        stem = self._stem(step, label)
        code, text = terminal.record(list(argv), stem, self.env, cwd or os.path.join(self.sandbox, "cwd"),
                                     self.secrets, timeout)
        self.artifacts += [f"{stem}.cast", f"{stem}.txt"]
        self.check(code == expect_exit,
                   f"{' '.join(argv)}: exit {code}, expected {expect_exit}; see {stem}.txt")
        for pattern in expect:
            self.check(re.search(pattern, text), f"{' '.join(argv)}: no /{pattern}/ in {stem}.txt")
        return text

    # ---------------------------------------------------------------------------------------- gui

    def note(self, text):
        """Something the run could not check here; printed with the result."""
        if text not in self.notes:
            self.notes.append(text)

    def may_write(self):
        """Whether this run may change the corpus on the forge (post, push, open requests). The local GitLab stack is a
        throwaway; the public GitHub repository only with `PERUSAL_QA_GITHUB_WRITES=1`."""
        return self.forge is not None and (self.forge.name == "gitlab"
                                           or os.environ.get("PERUSAL_QA_GITHUB_WRITES") == "1")

    def posted(self, text):
        """A comment the test posts, with the footer the person running it wants on posted text."""
        footer = os.environ.get("PERUSAL_QA_COMMENT_FOOTER", "")
        return f"{text}\n\n{footer}" if footer else text

    def activity(self, *args):
        """`scripts/corpus.py activity ...` of the corpus checkout, on the selected forge."""
        self.check(self.may_write(), "this run may not change the corpus on the forge")
        done = subprocess.run([sys.executable, "-B", os.path.join("scripts", "corpus.py"), "--forge", self.forge.name,
                               "activity", *args], cwd=self.corpus.checkout(), capture_output=True, text=True,
                              timeout=600)
        self.check(done.returncode == 0, f"corpus.py activity {' '.join(args)}: {done.stderr.strip()[-600:]}")
        return done.stdout

    def disposable_request(self):
        """A new throwaway request of the corpus: `(slug, url)`. Remove it with `drop_request(slug)`."""
        found = re.search(r"^(tmp-\d+): (\S+)$", self.activity("disposable"), re.MULTILINE)
        self.check(found, "corpus.py did not say which request it made")
        return found.group(1), found.group(2)

    def drop_request(self, slug):
        """Closes a disposable request and deletes the two branches it was made of."""
        self.activity("close", slug)
        branches = [f"corpus/pr/{slug}", f"corpus/base/{slug}"]
        done = subprocess.run(["git", "-C", self.corpus.checkout(), "push", "--quiet", f"{self.forge.repo_url}.git",
                               "--delete", *branches], env=self.env, capture_output=True, text=True, timeout=120)
        if done.returncode:
            self.note(f"the branches {' and '.join(branches)} are left on the host: {done.stderr.strip().splitlines()[0]}")

    def script(self, name, body):
        """A shell script on the app's PATH."""
        folder = os.path.join(self.sandbox, "fakes")
        os.makedirs(folder, exist_ok=True)
        path = os.path.join(folder, name)
        with open(path, "w") as handle:
            handle.write("#!/bin/sh\n" + body)
        os.chmod(path, 0o755)
        return path

    def sign_in(self):
        """Saves the forge token for the forge's host only. The app then runs without `PERUSAL_TOKEN`, which it would send
        to every configured host (gitlab.com too) as soon as it lists My reviews."""
        if not self.forge or self._signed_in:
            return
        host = urlsplit(self.forge.repo_url).netloc
        if self.forge.name == "gitlab":
            self.cli("host", "add", host, "--kind", "gitlab")
        self.cli("auth", "login", host, "--token-stdin", stdin=self.forge.token + "\n")
        self.env.pop("PERUSAL_TOKEN", None)
        self._signed_in = True

    def app(self, *args, cwd=None, onboarded=True, window_manager=None):
        """Starts `perusal` with `args` on the virtual desktop. First-run setup is skipped unless `onboarded=False`.

        No test may start a real agent or browser: AI runs a script that answers at once (`set_agent` replaces it) and
        `xdg-open` only writes down what it was given (`self.opened`)."""
        self._allow("gui")
        self.sign_in()
        self.script("xdg-open", f'echo "$@" >> "{self.opened}"\n')
        if not os.path.exists(os.path.join(self.sandbox, "fakes", "agent")):
            self.set_agent('echo "QA fake answer."\n')
        if onboarded:
            self.cli("config", "set", "onboarded", "true")
        if self._desktop is None:
            self._desktop = gui.Desktop(window_manager=window_manager)
        os.makedirs(self.results, exist_ok=True)
        env = dict(self.env, PATH=f"{os.path.join(self.sandbox, 'fakes')}{os.pathsep}{self.env['PATH']}")
        app = gui.App([os.path.join(self.bin_dir, "perusal"), *args], env,
                      cwd or os.path.join(self.sandbox, "cwd"), os.path.join(self.results, "app.log"), self._desktop)
        self._apps.append(app)
        return app

    def set_agent(self, body):
        """The script the app runs as its AI agent; the prompt is its last argument."""
        self.cli("config", "set", "agent_command", self.script("agent", body))

    def screenshot(self, app, step, label, spots=(), timeout=90):
        """Waits until every spot holds, saves the window and checks the saved picture. A gui workflow needs spots."""
        self._allow("gui")
        spots = list(spots)
        self.check(spots or self.info.type != "gui", f"{self.info.id}: a screenshot of a gui test needs pixel spots")
        path = f"{self._stem(step, label)}.png"
        if spots:
            try:
                app.wait_for(spots, timeout)
            except gui.GuiError:
                app.screenshot(path)  # keep what it looked like
                raise
        app.screenshot(path)
        self.artifacts.append(path)
        if spots:
            wrong = pixels.failures(pixels.read_png(path), spots)
            self.check(not wrong, f"{os.path.basename(path)}: {'; '.join(wrong)}")
            self.spots[os.path.basename(path)] = spots
            with open(os.path.join(self.results, pixels.MANIFEST), "w") as handle:
                lines = [f"{json.dumps(k)}: {json.dumps(v)}" for k, v in sorted(self.spots.items())]
                handle.write("{\n" + ",\n".join(lines) + "\n}\n")
        return path

    # ------------------------------------------------------------------------------------ the end

    def verify_artifacts(self):
        """A test that passed must have left what its type promises."""
        kinds = {"terminal": [".txt"], "gui": [".png"], "hybrid": [".txt", ".png"]}[self.info.type]
        for suffix in kinds:
            self.check(any(a.endswith(suffix) for a in self.artifacts),
                       f"a {self.info.type} test must save a {suffix} file")

    def close(self):
        for app in self._apps:
            app.close()
        if self._desktop:
            self._desktop.close()
        log = os.path.join(self.results, "app.log")
        if os.path.exists(log) and self.secrets:
            with open(log, errors="replace") as handle:
                text = handle.read()
            with open(log, "w") as handle:
                handle.write(terminal.redact(text, self.secrets))
