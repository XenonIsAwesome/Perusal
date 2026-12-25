"""WF-01: the agent page, the guides, the command schema, the installed skill, and the recipes as written."""

import json
import os
import re
import shlex

from harness.context import workflow

GUIDES = [["skill"], ["guide"], ["guide", "basics"], ["guide", "search", "drafts"], ["guide", "--all"],
          ["commands", "--json"], ["version"]]


@workflow("WF-01", forge=True)
def guides_and_recipes(ctx):
    """Steps 1 to 4."""
    for args in GUIDES:
        ctx.record(1, " ".join(args), *args)
    schema = json.loads(ctx.cli("commands", "--json"))
    ctx.check(schema["ok"] and schema["data"]["commands"], "`commands --json` has no commands")

    ctx.record(2, "skill install", "skill", "--install", "--dir", "./skills", expect=[r"created .*SKILL.md"])
    ctx.check(os.path.isfile(ctx.path("skills", "SKILL.md")), "SKILL.md was not written")
    ctx.record(2, "skill install again", "skill", "--install", "--dir", "./skills",
               expect=[r"(?i)unchanged|up to date|already"])

    ctx.record(3, "guide nope", "guide", "nope", expect_exit=2, expect=[r"basics", r"recipes"])

    ctx.record(4, "review open", "review", "open", ctx.url(1), timeout=300)
    text = ctx.record(4, "guide recipes", "guide", "recipes")
    follow_recipes(ctx, text)


def follow_recipes(ctx, text):
    """Runs every command line of `guide recipes` against the small request, filling in its placeholders."""
    target = ctx.forge.short_form(1)
    path = ctx.cli_json("files")[0]["path"]
    findings = [{"path": path, "start_line": 1, "end_line": 1, "body": "A finding from the recipe.", "severity": "nit"}]
    with open(ctx.path("findings.json"), "w") as handle:
        json.dump(findings, handle)
    with open(ctx.path("summary.md"), "w") as handle:
        handle.write("Reviewed by the QA harness.\n")
    lines = [line.strip() for line in text.splitlines() if line.strip().startswith("perusal-cli ")]
    ctx.check(len(lines) > 20, f"only {len(lines)} commands found in `guide recipes`")
    ctx.cli("review", "open", ctx.url(2), timeout=300)
    thread = str(next(t for t in ctx.cli_json("thread", "list", "--state", "all") if not t["general"])["id"])
    ctx.cli("review", "use", ctx.url(1))
    for number, line in enumerate(lines, 1):
        command = line.replace("github.com/o/r#5", shlex.quote(target)).replace("a.txt", shlex.quote(path))
        command = command.replace("./deploy.sh", "echo deployed")
        label = f"recipe {number:02} {line.split()[1]} {line.split()[2] if len(line.split()) > 2 else ''}"
        reason = None
        if command.startswith("perusal-cli gui "):
            reason = "starts the desktop app (WF-20 covers the hand-off)"
        elif re.search(r"--yes\b", command):
            reason = "posts to the host; posting is exercised on a disposable request by WF-11 and WF-12"
        elif "comment relocate 7" in command:
            reason = "needs a stale draft 7 (WF-11 relocates a draft)"
        if re.search(r"\b1234\b", command) and not reason:  # request #1 has no thread: read and dry-run one of #2
            command = command.replace("1234", thread) + f" -r {ctx.url(2)}"
            resolves = re.search(r"thread resolve|--resolve", command)
            ctx.shell(4, label, command, timeout=300,
                      expect_exit=6 if resolves and not ctx.forge.resolves_threads() else 0)
            continue
        if reason:
            ctx.note(4, label, f"{line}\n{reason}")
            continue
        ctx.shell(4, label, command, timeout=300)
