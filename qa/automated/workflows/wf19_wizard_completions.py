"""WF-19: wizard mode (a command built by choosing, posting included) and the shell completions of all five shells, with
real Tab presses; the review the completion offers is then opened in the app."""

import os
import shutil

from harness.context import workflow
from harness.hybrid import gui_open
from harness.layout import *  # noqa: F403
from harness.mockhost import MockHost

RUN = (r"Run this command\?", "y\r")
PROMPT = r"bash-[\d.]+[$#]"


@workflow("WF-19", forge=True)
def wizard_and_shell_completions(ctx):
    """Steps 1 to 4; corpus #24."""
    repo = os.path.join(ctx.sandbox, "gen")
    ctx.record(1, "generate a repository", "dev", "gen", repo, "--files", "3", "--lines", "30", expect=["generated"])
    wizard(ctx, repo)
    url = ctx.url(24)
    wizard_reply(ctx)
    scripts(ctx)
    tabs(ctx, repo, url)


def wizard(ctx, repo):
    """Step 1: `files --wizard`, then `--wizard` alone, on the generated repository."""
    ctx.record(1, "files wizard", "files", "--wizard", cwd=repo,
               inputs=[(r"Paths or quoted globs", "\r"), (r"Filter expression", "additions > 1\r"),
                       (r"Sort tiers", "\r"), (r"A saved preset", "\r"), (r"Add --saved\?", "n\r"),
                       (r"Add more options\?", "\r"), RUN],
               expect=[r"\$ perusal-cli files --filter 'additions > 1'", r"Command ready", r"src/m2/f2\.txt"])
    ctx.record(1, "the whole wizard", "--wizard", cwd=repo,
               inputs=[(r"Command", "comment add"), (r"comment add", "\r"), (r"\? BODY", "Looks wrong.\r"),
                       (r"File the comment is about", "f1\r"), (r"One line \(new side", "2\r"),
                       (r"Add --old\?", "n\r"), (r"Add more options\?", "\r"), RUN],
               expect=[r"\$ perusal-cli comment add 'Looks wrong\.' --path src/m1/f1\.txt --line 2"])
    ctx.record(1, "the draft is there", "comment", "list", cwd=repo, expect=[r"Looks wrong\."])


def wizard_reply(ctx):
    """Step 2: a reply built by the wizard, posted to a stand-in that answers the POST itself: nothing reaches the
    host. Posting still asks."""
    url = ctx.url(1)
    ctx.record(2, "open a request with a thread", "review", "open", url, timeout=300)
    thread = ctx.cli_json("thread", "list", "-r", url)[0]["id"]
    rule = ("POST", r"/(comments|notes|replies)$", 201, {}, {"id": 1, "body": "QA reply"})
    with MockHost(ctx.forge.api, [rule]) as mock:
        ctx.record(2, "reply through the wizard", "thread", "reply", "-r", url, "--wizard",
                   env={"PERUSAL_API_BASE": mock.url}, timeout=300,
                   inputs=[(r"Thread id", f"{thread}\r"), (r"\? BODY", "QA reply\r"), (r"Add --resolve\?", "n\r"),
                           (r"This posts to[\s\S]*Run this command\?", "y\r")],
                   expect=[r"This posts to", r"Run this command\? Yes"])
        ctx.check(any(seen.startswith("POST ") for seen in mock.seen), f"nothing was posted: {mock.seen}")


def scripts(ctx):
    """Step 3: each script is printed, and loads in its shell."""
    for shell in ("bash", "zsh", "fish", "powershell", "elvish"):
        ctx.record(3, f"{shell} script", "completions", shell, expect=[r"perusal-cli"])
    ctx.shell(3, "bash loads it", "bash --norc -c 'source <(perusal-cli completions bash) && complete -p perusal-cli'",
              expect=[r"_clap_complete_perusal_cli"])
    ctx.shell(3, "zsh loads it", "zsh -fc 'autoload -Uz compinit && compinit -u -D && "
              "source <(perusal-cli completions zsh) && print -r -- $_comps[perusal-cli]'", expect=[r"_clap"])
    ctx.shell(3, "fish loads it", "fish --no-config -c 'perusal-cli completions fish | source; and complete -C "
              "\"perusal-cli comp\"'", expect=[r"completions"])
    if shutil.which("elvish"):
        # elvish redraws its prompt line in place, so the `>` or `#` is mostly gone from the text the test reads; the
        # `user@host` at the right stays, and is drawn only once elvish listens
        ctx.terminal(3, "elvish loads it", ["elvish", "-norc"],
                     inputs=[(r"\w@\w", "eval (perusal-cli completions elvish | slurp); "
                              "put (has-key $edit:completion:arg-completer perusal-cli)\r"),
                             (r"(\$true|\$false)[\s\S]*\w@\w", "exit\r")], expect=[r"\$true"])
    else:
        ctx.unchecked("WF-19 step 3: elvish is not installed, its script is printed but not loaded")
    ctx.check(shutil.which("pwsh"), "PowerShell (pwsh) is not installed")
    ctx.shell(3, "powershell loads it", "pwsh -NoProfile -Command \"perusal-cli completions powershell | Out-String | "
              "Invoke-Expression; (TabExpansion2 'perusal-cli rev' 15).CompletionMatches.CompletionText\"",
              expect=[r"(?m)^review\s*$"], timeout=300)


def tab(ctx, label, line, expect=(), absent=()):
    """Types `line` in an interactive bash and presses Tab twice."""
    ctx.terminal(4, label, ["bash", "--norc", "--noprofile", "-i"],
                 inputs=[(PROMPT, "source <(perusal-cli completions bash)\r"), (PROMPT, f"{line}\t\t"),
                         (r"@last", "\x15exit\r")], expect=list(expect), absent=list(absent))


def tabs(ctx, repo, url):
    """Step 4: Tab after --db / --home and on a TARGET, then the offered request in the app."""
    mine = os.path.join(ctx.sandbox, "mine.sqlite")
    other = os.path.join(ctx.sandbox, "other.sqlite")
    home = os.path.join(ctx.sandbox, "nowhere")
    ctx.record(4, "a review in a database of its own", "--db", mine, "-C", repo, "review", "open", ":feature")
    # the default database has a review #2 that mine does not: what is offered says which one was read
    tab(ctx, "tab in the default database", "perusal-cli -r ", expect=[r"#2"])
    tab(ctx, "tab after --db", f"perusal-cli --db {mine} -r ", expect=[r"#1"], absent=[r"#2"])
    tab(ctx, "tab on a target", f"perusal-cli --db {mine} review open ", expect=[r"#1", r"@last"], absent=[r"#2"])
    tab(ctx, "a database that is not there", f"perusal-cli --db {other} -r ", expect=[r"@last"], absent=[r"#\d"])
    tab(ctx, "a home that is not there", f"perusal-cli --home {home} -r ", expect=[r"@last"], absent=[r"#\d"])
    ctx.check(not os.path.exists(other) and not os.path.exists(home), "completion created a database or a folder")
    ctx.record(4, "open the request", "review", "open", url, timeout=300)
    tab(ctx, "tab offers the request", "perusal-cli -r ", expect=[r"@last[\s\S]*#\d"])
    app = gui_open(ctx, 4, "the offered request in the app", url)
    ctx.screenshot(app, 4, "the request in the app", [OVERVIEW_TAB, BAR_READY])
    app.close()
