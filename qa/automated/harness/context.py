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
import time
from dataclasses import dataclass
from urllib.parse import urlsplit

import pixels

from . import gui, notifications, terminal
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


def _posts_nothing(shown):
    """A sign-in, or a `submit` that cannot send: a preview, or one with nobody to say yes."""
    if "auth login" in shown:
        return True
    return "perusal-cli submit" in shown and "--yes" not in shown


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
        self._daemon = None
        self._attached = 0
        self._signed_in = False
        self._labels_chosen = False
        self.notes = []
        self.spots = {}
        self.opened = os.path.join(sandbox, "opened.txt")  # what the app asked the browser to open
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

    def _waited_out_rate_limit(self, output, attempt):
        """Whether the command should run again, having waited as long as the host asked. Only on a read-only forge,
        where running a command twice changes nothing on the host."""
        found = RATE_LIMITED.search(output)
        if not (found and attempt < RETRIES and self.forge and self.forge.read_only):
            return False
        time.sleep(min(int(found.group(1)), 120) + 1)
        return True

    def disposable(self, fresh=False):
        """A request of the corpus this test may post on; removed when the test ends. `fresh` asks for one that no earlier
        run has used, for a test whose pictures show what is on it."""
        self.check(self.forge is not None, "this test is not registered with forge=True")
        if self.forge.read_only:
            raise ReadOnly(f"posting to {self.forge.host} is off (PERUSAL_QA_{self.forge.name.upper()}_READONLY)")
        made = Disposable(self.forge, self.corpus, os.path.join(self.sandbox, "disposable"), fresh)
        self._disposables.append(made)
        return made

    def url(self, request):
        self.check(self.forge is not None, "this test is not registered with forge=True")
        return self.forge.request_url(request)

    def corpus_clone(self, name="corpus"):
        return self.corpus.clone(os.path.join(self.sandbox, name))

    def cli(self, *args, cwd=None, expect_exit=0, timeout=120, stdin=None):
        """Runs `perusal-cli` without recording it and returns its standard output."""
        for attempt in range(RETRIES + 1):
            done = subprocess.run(["perusal-cli", *args], capture_output=True, text=True, env=self.env, input=stdin,
                                  cwd=cwd or os.path.join(self.sandbox, "cwd"), timeout=timeout,
                                  executable=os.path.join(self.bin_dir, "perusal-cli"))
            if not self._waited_out_rate_limit(done.stdout + done.stderr, attempt):
                break
        self.check(done.returncode == expect_exit,
                   f"perusal-cli {' '.join(args)}: exit {done.returncode}, expected {expect_exit}: {done.stderr}")
        return done.stdout

    def cli_any(self, *args, timeout=300):
        """Everything `perusal-cli` prints, whatever its exit code: for comparing an error with the app's."""
        done = subprocess.run(["perusal-cli", *args], capture_output=True, text=True, env=self.env,
                              cwd=os.path.join(self.sandbox, "cwd"), timeout=timeout,
                              executable=os.path.join(self.bin_dir, "perusal-cli"))
        return done.stdout + done.stderr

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
        refused = self.forge and self.forge.read_only and code == 4 and NEEDS_WRITE in text
        if refused and self.forge.submit_token and not inputs and _posts_nothing(shown):
            # again with the token that may submit, in every place this command was given the read-only one
            given = dict(self.env, **(env or {}))
            swapped = {k: self.forge.submit_token for k, v in given.items() if v == self.forge.token}
            code, text = terminal.record(list(argv), stem, dict(given, **swapped),
                                         cwd or os.path.join(self.sandbox, "cwd"), self.secrets, timeout, inputs,
                                         display)
            refused = code == 4 and NEEDS_WRITE in text
        if refused:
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

    def web(self, step, label, action, url, *args):
        """The local GitLab's web page in a browser (`harness/web.js`), signed in with the stack's test account."""
        profile = os.path.join(self.sandbox, "web-home")
        database = os.path.join(profile, ".pki", "nssdb")
        if not os.path.exists(database):
            os.makedirs(database)
            for command in (["-N", "--empty-password"], ["-A", "-n", "qa", "-t", "C,,", "-i",
                                                         self.env["PERUSAL_CA_FILE"]]):
                subprocess.run(["certutil", "-d", f"sql:{database}", *command], check=True, capture_output=True,
                               timeout=60)
        modules = subprocess.run(["npm", "root", "-g"], check=True, capture_output=True, text=True).stdout.strip()
        browsers = os.environ.get("PLAYWRIGHT_BROWSERS_PATH") or os.path.expanduser("~/.cache/ms-playwright")
        picture = os.path.join(self.results, f"step{step:02}-web-{label_slug(label)}.png")
        os.makedirs(self.results, exist_ok=True)
        script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "web.js")
        self.terminal(step, label, ["node", script, action, url, picture, *args], timeout=600, env={
            "HOME": profile, "NODE_PATH": modules, "PLAYWRIGHT_BROWSERS_PATH": browsers, "CHROMIUM_KEEP_HOME": "1",
            "GITLAB_USER": os.environ["GITLAB_USER"], "GITLAB_PASSWORD": os.environ["GITLAB_PASSWORD"]})

    def has_web(self):
        """Whether this run can open the forge's web page: the local GitLab, whose test account's password is public."""
        return self.forge.name == "gitlab" and not self.forge.read_only and "GITLAB_PASSWORD" in os.environ

    def note(self, step, label, text):
        """A snapshot that says what a step did not run, and why."""
        stem = self._stem(step, label)
        with open(f"{stem}.txt", "w") as handle:
            handle.write(f"NOT RUN: {terminal.redact(text, self.secrets)}\n")
        self.artifacts.append(f"{stem}.txt")

    # ---------------------------------------------------------------------------------------- gui

    def unchecked(self, text):
        """Something the run could not check here; printed with the result."""
        if text not in self.notes:
            self.notes.append(text)

    def may_write(self):
        """Whether this run may change the corpus on the forge (post, push, open requests). The local GitLab stack is a
        throwaway; the public GitHub repository only with `PERUSAL_QA_GITHUB_WRITES=1`."""
        return self.forge is not None and not self.forge.read_only and (
            self.forge.name == "gitlab" or os.environ.get("PERUSAL_QA_GITHUB_WRITES") == "1")

    def posted(self, text):
        """A comment the test posts, with the footer the person running it wants on posted text."""
        footer = os.environ.get("PERUSAL_QA_COMMENT_FOOTER", "")
        return f"{text}\n\n{footer}" if footer else text

    def activity(self, *args):
        """`scripts/corpus.py activity ...` of the corpus checkout, on the selected forge."""
        self.check(self.may_write(), "this run may not change the corpus on the forge")
        pushed = next((d for d in self._disposables if args[0] in ("push-more", "force-push") and d.slug in args), None)
        before = pushed.head() if pushed else None
        done = subprocess.run([sys.executable, "-B", os.path.join("scripts", "corpus.py"), "--forge", self.forge.name,
                               "activity", *args], cwd=self.corpus.checkout(), capture_output=True, text=True,
                              timeout=600)
        self.check(done.returncode == 0, f"corpus.py activity {' '.join(args)}: {done.stderr.strip()[-600:]}")
        # GitLab shows a push to a merge request only once its background job has run
        deadline = time.monotonic() + 180
        while pushed and pushed.head() == before and time.monotonic() < deadline:
            time.sleep(2)
        self.check(not pushed or pushed.head() != before, f"{self.forge.host} does not show the push")
        return done.stdout

    def reset_corpus(self, *slugs):
        """`scripts/corpus.py reset`: puts requests an activity changed back to their canonical state."""
        self.check(self.may_write(), "this run may not change the corpus on the forge")
        done = subprocess.run([sys.executable, "-B", os.path.join("scripts", "corpus.py"), "--forge", self.forge.name,
                               "reset", *slugs], cwd=self.corpus.checkout(), capture_output=True, text=True,
                              timeout=600)
        self.check(done.returncode == 0, f"corpus.py reset {' '.join(slugs)}: {done.stderr.strip()[-600:]}")

    def script(self, name, body):
        """A shell script on the app's PATH."""
        folder = os.path.join(self.sandbox, "fakes")
        os.makedirs(folder, exist_ok=True)
        path = os.path.join(folder, name)
        with open(path, "w") as handle:
            handle.write("#!/bin/sh\n" + body)
        os.chmod(path, 0o755)
        return path

    def _not_on_read_only_gitlab(self):
        """gitlab.com: a `read_api` token cannot sign in, and the spots of the GUI workflows were never measured there."""
        if self.info.type == "gui" and self.forge and self.forge.name == "gitlab" and self.forge.read_only:
            raise ReadOnly("GUI workflows run on GitHub and the local GitLab, not on a read-only GitLab")

    def sign_in(self):
        """Saves the forge token for the forge's host only. The app then runs without `PERUSAL_TOKEN`, which it would send
        to every configured host (gitlab.com too) as soon as it lists My reviews."""
        self._not_on_read_only_gitlab()
        if not self.forge or self._signed_in:
            return
        if self.forge.name == "gitlab" and self.forge.read_only:  # as for a recorded `auth login` that is refused
            raise ReadOnly("Perusal refuses a read-only token here, so the workflow cannot sign in")
        host = urlsplit(self.forge.repo_url).netloc
        if self.forge.name == "gitlab":
            self.cli("host", "add", host, "--kind", "gitlab")
        self.cli("auth", "login", host, "--token-stdin", stdin=self.forge.token + "\n")
        self.env.pop("PERUSAL_TOKEN", None)
        self._signed_in = True

    def keep_button_labels(self):
        """Leaves the app's button labels on, as a fresh install has them. Without this the harness turns them off before
        the first start, so the other workflows' pixel positions are those of the icon-only buttons. Call it first."""
        self._labels_chosen = True

    def gui_env(self, onboarded=True, window_manager=None):
        """The environment a `perusal-cli` command needs to start the app itself (`gui open` with no app running):
        the virtual desktop, the fakes, and `PERUSAL_GUI` set to a wrapper that writes down the app's pid."""
        self._prepare_app(onboarded, window_manager)
        wrapper = self.script("perusal-gui", f'echo $$ >> "{self._pids}"\n'
                              f'exec "{os.path.join(self.bin_dir, "perusal")}" "$@" >> '
                              f'"{os.path.join(self.results, "app.log")}" 2>&1\n')
        return {"DISPLAY": self._desktop.display, "PERUSAL_GUI": wrapper, "PATH": self._app_path()}

    def started_app(self):
        """The window of the app the last command started through `gui_env`. It waits for a start it has not seen yet:
        a command that starts the app in the background returns before the app has written its pid."""
        deadline = time.monotonic() + 30
        pids = []
        while len(pids) <= self._attached and time.monotonic() < deadline:
            time.sleep(0.2)
            if os.path.exists(self._pids):
                with open(self._pids) as handle:
                    pids = handle.read().split()
        self.check(len(pids) > self._attached, "no app was started")
        self._attached = len(pids)
        app = gui.App.attach(self._desktop, self.env, int(pids[-1]), os.path.join(self.results, "app.log"))
        self._apps.append(app)
        return app

    @property
    def _pids(self):
        return os.path.join(self.sandbox, "app.pids")

    def _app_path(self):
        return f"{os.path.join(self.sandbox, 'fakes')}{os.pathsep}{self.env['PATH']}"

    def _prepare_app(self, onboarded, window_manager):
        self._not_on_read_only_gitlab()
        self.sign_in()
        self.script("xdg-open", f'echo "$@" >> "{self.opened}"\n')
        if not os.path.exists(os.path.join(self.sandbox, "fakes", "agent")):
            self.set_agent('echo "QA fake answer."\n')
        if onboarded:
            self.cli("config", "set", "onboarded", "true")
        if not self._labels_chosen:
            self.cli("config", "set", "button_labels", "false")
            self._labels_chosen = True
        if self._desktop is None:
            self._desktop = gui.Desktop(window_manager=window_manager)
        os.makedirs(self.results, exist_ok=True)

    def app(self, *args, cwd=None, onboarded=True, window_manager=None):
        """Starts `perusal` with `args` on the virtual desktop. First-run setup is skipped unless `onboarded=False`.

        No test may start a real agent or browser: AI runs a script that answers at once (`set_agent` replaces it) and
        `xdg-open` only writes down what it was given (`self.opened`)."""
        self._allow("gui")
        self._prepare_app(onboarded, window_manager)
        env = dict(self.env, PATH=self._app_path())
        app = gui.App([os.path.join(self.bin_dir, "perusal"), *args], env,
                      cwd or os.path.join(self.sandbox, "cwd"), os.path.join(self.results, "app.log"), self._desktop)
        self._apps.append(app)
        return app

    def notification_daemon(self):
        """A real notification daemon for this test: the command line and the app send to it from here on."""
        if self._daemon is None:
            if self._desktop is None:
                self._desktop = gui.Desktop()
            self._daemon = notifications.Daemon(self._desktop.display, self.sandbox)
            self.env["DBUS_SESSION_BUS_ADDRESS"] = self._daemon.address
        return self._daemon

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
        for made in self._disposables:
            made.close()
        for app in self._apps:
            app.close()
        if self._daemon:
            self._daemon.close()
        if self._desktop:
            self._desktop.close()
        log = os.path.join(self.results, "app.log")
        if os.path.exists(log) and self.secrets:
            with open(log, errors="replace") as handle:
                text = handle.read()
            with open(log, "w") as handle:
                handle.write(terminal.redact(text, self.secrets))
