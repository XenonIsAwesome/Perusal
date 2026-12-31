"""WF-04: opening requests, the Recent list and finding requests."""

import os
import re
import subprocess

from harness.context import workflow


@workflow("WF-04", forge=True)
def open_recent_and_find(ctx):
    """Steps 1 to 5."""
    project = f"{ctx.forge.host}/{ctx.forge.project}"

    ctx.record(1, "open by url", "review", "open", ctx.url(1), timeout=300)
    ctx.record(1, "open short form", "review", "open", ctx.forge.short_form(20), timeout=300)
    ctx.record(1, "show draft", "review", "show", expect=[r"(?i)draft", r"on-call"])

    ctx.record(2, "open merged", "review", "open", ctx.url(17), expect=[r"(?i)merged"], timeout=300)
    ctx.record(2, "files of merged", "files", expect=[r"(?m)^(added|modified)"])
    ctx.check(ctx.cli_json("files", "--all") and len(ctx.cli_json("files", "--all")) == 2, "#17 does not show 2 files")
    ctx.record(2, "open fast-forwarded", "review", "open", ctx.url(18), expect=[r"(?i)merged"], timeout=300)
    ctx.record(2, "files of fast-forwarded", "files")
    ctx.check(len(ctx.cli_json("files", "--all")) == 1, "#18 does not show 1 file")
    ctx.record(2, "open closed", "review", "open", ctx.url(19), expect=[r"(?i)closed"], timeout=300)
    ctx.record(2, "recent merged", "review", "list", "--mr-state", "merged", expect=[r"footer", r"startup log"])
    ctx.record(2, "recent", "review", "list", expect=[r"(?i)open", r"(?i)closed", r"(?i)merged"])
    # refresh names requests by URL: the merged ones are not among them, an open one is
    number = ctx.forge.number
    ctx.record(2, "refresh all", "review", "refresh", "--all",
               expect=[rf"(pull|merge_requests)/{number(20)}\b"],
               absent=[rf"(pull|merge_requests)/({number(17)}|{number(18)})\b"], timeout=300)

    if ctx.forge.name == "gitlab":  # a self-hosted host is added once (`guide auth`); unknown ones are taken for GitHub
        ctx.record(3, "add the host", "host", "add", ctx.forge.host, "--kind", "gitlab")
    listing = ["mr", "list", project, "--role", "any"]
    text = ctx.record(3, "mr list all", *listing, "--state", "all", expect_exit=(0, 6), timeout=300)
    if re.search(r"sessions are bound to their configured repositories", text):
        ctx.note(3, "mr list filters", "this sandbox's GitHub proxy refuses the account-wide search API that `mr list` "
                 "needs, so its --label, --draft and --query filters were not run against GitHub here")
    else:
        # A project lists its 100 newest requests, and the throwaway ones of earlier runs fill that list on GitHub: no
        # fixture is sure to be in it. Open ones are asked for alone below, where the closed throwaways do not count.
        ctx.check(re.search(r"\s(merged|closed)\s", text), "`mr list --state all` lists no finished request")
        ctx.record(3, "mr list open", *listing, expect=[r"on-call"], timeout=300)
        drafts = ctx.record(3, "mr list draft label", *listing, "--label", "needs-review", "--draft", "only",
                            expect=[r"on-call"], timeout=300)
        ctx.check("footer" not in drafts and "tracker" not in drafts, "the label and draft filters did not narrow")
        ctx.record(3, "mr list query", *listing, "--query", "kingfisher", expect=[r"on-call"], timeout=300)
    ctx.record(3, "mr show", "mr", "show", ctx.url(20), expect=[r"(?i)draft", r"needs-review"], timeout=300)
    ctx.record(3, "mr url", "mr", "url", ctx.url(20), expect=[r"20"])

    repo = os.path.join(ctx.sandbox, "head")
    subprocess.run(["git", "clone", "--quiet", "--branch", "corpus/pr/draft-overview", "--single-branch",
                    f"{ctx.forge.repo_url}.git", repo], check=True, env=ctx.env)
    ctx.record(4, "mr find", "mr", "find", cwd=repo, expect=[r"/pull/20$|merge_requests/20$"], timeout=300)
    ctx.record(4, "mr open dry run", "mr", "open", ctx.url(20), "--dry-run", expect=[r"20"])
    me = ctx.cli_json("mr", "show", ctx.url(1))["author"]
    ctx.record(4, "request review dry run", "mr", "request-review", me, "--mr", ctx.url(1), "--dry-run",
               expect=[r"(?i)dry run|would"])

    ctx.record(5, "offline seen", "--offline", "review", "open", ctx.url(1))
    ctx.record(5, "offline unseen", "--offline", "review", "open", ctx.url(2), expect_exit=5,
               expect=[r"(?i)offline"])
