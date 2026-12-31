"""WF-17: signing in every way, hosts and doctor. The token is piped in from the environment and must never show. `gh`,
`glab` and the device-flow endpoints are stand-ins, so no login of the person running this is read."""

import glob
import os
import shutil
import stat

from harness.context import workflow
from harness.mockhost import MockHost

FAKE_CLI = """#!/bin/sh
# stands in for gh and glab: one login, whose token is $QA_TOKEN
case "$(basename "$0") $*" in
  "gh auth status") [ "$QA_KIND" = github ] && printf '%s\\n  Logged in to %s account qa\\n' "$QA_HOST" "$QA_HOST" ;;
  "gh auth token"*) echo "$QA_TOKEN" ;;
  "glab auth status") [ "$QA_KIND" = gitlab ] && printf '%s\\n  Logged in to %s as qa\\n  Token: %s\\n' "$QA_HOST" "$QA_HOST" "$QA_TOKEN" ;;
  "glab auth status"*) printf '%s\\n  Token: %s\\n' "$QA_HOST" "$QA_TOKEN" ;;
  *) exit 1 ;;
esac
"""


@workflow("WF-17", forge=True)
def sign_in_hosts_and_doctor(ctx):
    """Steps 1, 3, 4 and part of 5; step 2 (the desktop app's settings and the keychain) is the GUI tests' part."""
    host, kind = ctx.forge.host, ctx.forge.name
    # this workflow is all sign-in, which a read-only token is refused; it posts nothing
    token = ctx.forge.read_only and ctx.forge.submit_token or ctx.forge.token
    tools = os.path.join(ctx.sandbox, "tools")
    os.makedirs(tools)
    for name in ("gh", "glab"):
        path = os.path.join(tools, name)
        with open(path, "w") as handle:
            handle.write(FAKE_CLI)
        os.chmod(path, 0o755)
    ctx.env.update(PERUSAL_TOKEN="", QA_TOKEN=token, QA_HOST=host, QA_KIND=kind,
                   PATH=f"{tools}{os.pathsep}{ctx.env['PATH']}")
    status = ["auth", "status", host]

    def signed_out(step, label):
        ctx.record(step, label, "auth", "logout", host, "--yes")
        ctx.record(step, f"{label} status", *status, expect_exit=4, expect=[r"not.signed.in|not_signed_in"])

    def clean(*args):
        out = ctx.cli(*args)
        ctx.check(token not in out, f"the token is in the output of {' '.join(args)}")

    self_hosted_gitlab = kind == "gitlab" and host != "gitlab.com"  # gitlab.com and GitHub need no `host add`
    if not self_hosted_gitlab:
        ctx.record(1, "status signed out", *status, expect_exit=4)
        ctx.record(1, "token page", "auth", "token-page", host)
    ctx.record(1, "host list", "host", "list", expect=[r"github\.com", r"gitlab\.com"])
    if self_hosted_gitlab:
        ctx.record(1, "status of an unknown host", *status, expect_exit=3, expect=[r"host add"])
        ctx.record(1, "add the stack", "host", "add", host, "--kind", "gitlab")
        ctx.record(1, "status signed out", *status, expect_exit=4)
        ctx.record(1, "token page", "auth", "token-page", host)
    ctx.record(1, "add a host", "host", "add", "git.example.com", "--kind", "gitlab")
    ctx.record(1, "hosts", "host", "list", expect=[r"git\.example\.com"])
    ctx.shell(1, "remove without yes", "perusal-cli host remove git.example.com < /dev/null", expect_exit=7)
    ctx.record(1, "remove a host", "host", "remove", "git.example.com", "--yes")
    ctx.record(1, "positional token", "auth", "login", host, "not-a-real-token-123456", expect_exit=2,
               expect=[r"never given as an argument"], absent=[r"not-a-real-token"])
    # a stand-in says 401: the real host may sit behind a proxy that puts its own credential on every request
    unauthorized = ("GET", r".", 401, {"Content-Type": "application/json"}, {"message": "401 Unauthorized"})
    with MockHost(ctx.forge.api, [unauthorized]) as mock:
        ctx.shell(1, "rejected token", f"echo not-a-real-token-123456 | perusal-cli auth login {host} --token-stdin",
                  expect_exit=4, env={"PERUSAL_API_BASE": mock.url}, absent=[r"error.*not-a-real-token"])
    ctx.shell(1, "login from stdin", f'printf %s "$QA_TOKEN" | perusal-cli auth login {host} --token-stdin')
    ctx.record(1, "status", *status, expect=[r"ok"])
    clean("auth", "status", "--json")
    files = glob.glob(os.path.join(ctx.env["XDG_CONFIG_HOME"], "perusal", "tokens", "*"))
    ctx.check(files and all(stat.S_IMODE(os.stat(f).st_mode) == 0o600 for f in files),
              f"token files are not 0600: {files}")
    ctx.shell(1, "logout without yes", f"perusal-cli auth logout {host} < /dev/null", expect_exit=7)
    signed_out(1, "logout")

    ctx.record(1, "login from the cli tool", "auth", "login", host, "--from-cli", expect=[r"(?i)signed in|saved"])
    signed_out(1, "logout again")
    ctx.record(1, "import", "auth", "import", expect=[r"(?i)" + host.split(":")[0]])
    signed_out(1, "logout after import")

    ctx.env["PERUSAL_TOKEN"] = token
    ctx.record(1, "login from PERUSAL_TOKEN", "auth", "login", host)
    ctx.env["PERUSAL_TOKEN"] = ""
    signed_out(1, "logout after env")

    paths = ("/login/device/code", "/login/oauth/access_token") if kind == "github" \
        else ("/oauth/authorize_device", "/oauth/token")
    json_type = {"Content-Type": "application/json"}
    rules = [("POST", f"{paths[0]}$", 200, json_type, {"device_code": "dc", "user_code": "ABCD-1234",
                                                       "verification_uri": f"https://{host}/device", "interval": 0}),
             ("POST", f"{paths[1]}$", 200, json_type, {"access_token": token})]
    with MockHost(ctx.forge.api, rules) as mock:
        ctx.record(1, "device flow", "auth", "login", host, "--device", "--client-id", "qa-client",
                   env={"PERUSAL_OAUTH_BASE": mock.url}, expect=[r"ABCD-1234"])
    ctx.record(1, "status after device", *status, expect=[r"ok"])
    ctx.note(2, "desktop settings", "signing in from the app and reading it here is the GUI tests' part")
    ctx.note(2, "keychain", "there is no GNOME Keyring or KWallet in this environment (PERUSAL_NO_KEYRING=1)")

    # step 3
    files = glob.glob(os.path.join(ctx.env["XDG_CONFIG_HOME"], "perusal", "tokens", "*"))
    os.chmod(files[0], 0o644)
    ctx.record(3, "doctor", "doctor", expect=[r"(?i)token"])
    ctx.record(3, "doctor fix", "doctor", "--fix", "--strict", expect_exit=(0, 1))
    ctx.check(stat.S_IMODE(os.stat(files[0]).st_mode) == 0o600, "doctor --fix left the token file readable")
    clean("doctor", "--json")

    # step 4: signed out
    signed_out(4, "sign out")
    ctx.record(4, "open while signed out", "review", "open", ctx.url(1), expect_exit=4,
               expect=[r"auth login"], timeout=300)

    # step 5: an empty PERUSAL_CA_FILE is as good as none; the desktop app's browser sign-in is the GUI tests' part
    ctx.record(5, "doctor with an empty CA file", "doctor", env={"PERUSAL_CA_FILE": ""},
               absent=[r"(?m)^\S+\s+ca\s"])
    ctx.note(5, "app sign-in", "the desktop app's browser sign-in against the private CA is the GUI tests' part")
    app = os.path.join(ctx.bin_dir, "perusal")
    if kind != "github":
        ctx.note(5, "app with an empty CA file", "opening a github.com request: see the --forge github run")
    elif not os.path.exists(app) or not shutil.which("xvfb-run"):
        ctx.note(5, "app with an empty CA file", "the desktop app is not built, or there is no xvfb-run")
    else:
        # the app has no output to read: what it opened is in its database
        other = {"PERUSAL_HOME": ctx.path("app-home"), "PERUSAL_CA_FILE": "", "PERUSAL_TOKEN": token}
        ctx.shell(5, "app with an empty CA file",
                  f"timeout 20 xvfb-run -a {app} {ctx.url(1)} < /dev/null; code=$?; echo exit $code; test $code = 124",
                  env=other, expect=[r"exit 124"], timeout=60)
        ctx.record(5, "what the app opened", "review", "list", env=other, expect=[r"perusal-corpus"])
