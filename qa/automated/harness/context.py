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
import time
from dataclasses import dataclass

from . import gui, terminal
from .disposable import Disposable

# Settings of the person running the harness that must not leak into a test.
DROPPED = ("PERUSAL_", "GH_TOKEN", "GITHUB_TOKEN", "GLAB_TOKEN", "WAYLAND_DISPLAY", "DISPLAY", "PAGER")
# how Perusal refuses a token that can only read (GitLab `read_api`), with exit 4
NEEDS_WRITE = "lacks the `api` scope"
# how Perusal says a host asked it to slow down; gitlab.com does so for a minute at a time
RATE_LIMITED = re.compile(r"rate limited, retry in (\d+)s")
RETRIES = 3


class CheckFailed(Exception):
    pass


class ReadOnly(Exception):
    """The forge may not be posted to: the workflow ends here, having passed everything before."""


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
        self._disposables = []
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
            if os.environ.get("PERUSAL_CA_FILE"):  # the GitLab stack's CA, or a TLS-inspecting proxy's
                env["PERUSAL_CA_FILE"] = os.environ["PERUSAL_CA_FILE"]
        return env

    def _git_credentials(self, env):
        """Lets git fetch a private corpus project: the sandboxed HOME has none of the user's credential helpers. The
        helper reads the token from the environment, so it is never written to disk."""
        key = f"credential.{'/'.join(self.forge.repo_url.split('/')[:3])}.helper"
        helper = '!f(){ echo username=oauth2; echo "password=$PERUSAL_TOKEN"; };f'
        subprocess.run(["git", "config", "--file", os.path.join(env["HOME"], ".gitconfig"), key, helper], check=True)

    # ------------------------------------------------------------------------------------- shared

    @property
    def secrets(self):
        return self.forge.secrets if self.forge else []

    def check(self, condition, message):
        if not condition:
            raise CheckFailed(terminal.redact(message, self.secrets))

    def _waited_out_rate_limit(self, output, attempt):
        """Whether the command should run again, having waited as long as the host asked. Only on a read-only forge,
        where running a command twice changes nothing on the host."""
        found = RATE_LIMITED.search(output)
        if not (found and attempt < RETRIES and self.forge and self.forge.read_only):
            return False
        time.sleep(min(int(found.group(1)), 120) + 1)
        return True

    def disposable(self):
        """A fresh request of the corpus this test may post on; removed when the test ends."""
        self.check(self.forge is not None, "this test is not registered with forge=True")
        if self.forge.read_only:
            raise ReadOnly(f"posting to {self.forge.host} is off (PERUSAL_QA_{self.forge.name.upper()}_READONLY)")
        made = Disposable(self.forge, self.corpus, os.path.join(self.sandbox, "disposable"))
        self._disposables.append(made)
        return made

    def url(self, request):
        self.check(self.forge is not None, "this test is not registered with forge=True")
        return self.forge.request_url(request)

    def corpus_clone(self, name="corpus"):
        return self.corpus.clone(os.path.join(self.sandbox, name))

    def cli(self, *args, cwd=None, expect_exit=0, timeout=120):
        """Runs `perusal-cli` without recording it and returns its standard output."""
        for attempt in range(RETRIES + 1):
            done = subprocess.run(["perusal-cli", *args], capture_output=True, text=True, env=self.env,
                                  cwd=cwd or os.path.join(self.sandbox, "cwd"), timeout=timeout,
                                  executable=os.path.join(self.bin_dir, "perusal-cli"))
            if not self._waited_out_rate_limit(done.stdout + done.stderr, attempt):
                break
        self.check(done.returncode == expect_exit,
                   f"perusal-cli {' '.join(args)}: exit {done.returncode}, expected {expect_exit}: {done.stderr}")
        return done.stdout

    def cli_json(self, *args, **kwargs):
        return json.loads(self.cli(*args, "--json", **kwargs))["data"]

    def path(self, *parts):
        """A file in the test's working folder (where commands run by default)."""
        return os.path.join(self.sandbox, "cwd", *parts)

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

    def terminal(self, step, label, argv, cwd=None, expect_exit=0, expect=(), timeout=120, absent=(), inputs=(),
                 env=None, display=None):
        """Records `argv`, then checks its exit code (a number or a tuple of allowed ones), that every regular
        expression of `expect` is in its output and none of `absent` is. `inputs` are `(pattern, keys)` typed at the
        terminal; `env` adds variables for this command only."""
        self._allow("terminal")
        stem = self._stem(step, label)
        for attempt in range(RETRIES + 1):
            code, text = terminal.record(list(argv), stem, dict(self.env, **(env or {})),
                                         cwd or os.path.join(self.sandbox, "cwd"), self.secrets, timeout, inputs,
                                         display)
            if not self._waited_out_rate_limit(text, attempt):
                break
        self.artifacts += [f"{stem}.cast", f"{stem}.txt"]
        shown = display or " ".join(argv)
        if self.forge and self.forge.read_only and code == 4 and NEEDS_WRITE in text:
            why = "Perusal refuses a read-only token here"
            if "auth login" in shown:  # nothing after a sign-in works without it
                raise ReadOnly(f"{why}: {shown}")
            with open(f"{stem}.txt", "a") as handle:
                handle.write(f"NOT CHECKED: {why}; the local forge's run checks this command\n")
            return text
        wanted = expect_exit if isinstance(expect_exit, tuple) else (expect_exit,)
        self.check(code in wanted, f"{shown}: exit {code}, expected {expect_exit}; see {stem}.txt")
        for pattern in expect:
            self.check(re.search(pattern, text), f"{shown}: no /{pattern}/ in {stem}.txt")
        for pattern in absent:
            self.check(not re.search(pattern, text), f"{shown}: /{pattern}/ in {stem}.txt")
        return text

    def record(self, step, label, *args, **kwargs):
        """`terminal` for a `perusal-cli` command."""
        return self.terminal(step, label, ["perusal-cli", *args], **kwargs)

    def shell(self, step, label, script, **kwargs):
        """Records a shell line: pipes, redirections, signals."""
        return self.terminal(step, label, ["sh", "-c", script], display=script, **kwargs)

    def note(self, step, label, text):
        """A snapshot that says what a step did not run, and why."""
        stem = self._stem(step, label)
        with open(f"{stem}.txt", "w") as handle:
            handle.write(f"NOT RUN: {terminal.redact(text, self.secrets)}\n")
        self.artifacts.append(f"{stem}.txt")

    # ---------------------------------------------------------------------------------------- gui

    def app(self, *args, cwd=None, onboarded=True):
        """Starts `perusal` with `args` on the virtual desktop. First-run setup is skipped unless `onboarded=False`."""
        self._allow("gui")
        if onboarded:
            self.cli("config", "set", "onboarded", "true")
        if self._desktop is None:
            self._desktop = gui.Desktop()
        os.makedirs(self.results, exist_ok=True)
        app = gui.App([os.path.join(self.bin_dir, "perusal"), *args], self.env,
                      cwd or os.path.join(self.sandbox, "cwd"), os.path.join(self.results, "app.log"), self._desktop)
        self._apps.append(app)
        return app

    def screenshot(self, app, step, label):
        self._allow("gui")
        path = f"{self._stem(step, label)}.png"
        app.screenshot(path)
        self.artifacts.append(path)
        return path

    # ------------------------------------------------------------------------------------ the end

    def verify_artifacts(self):
        """A test that passed must have left what its type promises."""
        kinds = {"terminal": [".txt"], "gui": [".png"], "hybrid": [".txt", ".png"]}[self.info.type]
        for suffix in kinds:
            self.check(any(a.endswith(suffix) for a in self.artifacts),
                       f"a {self.info.type} test must save a {suffix} file")

    def close(self):
        for made in self._disposables:
            made.close()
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
