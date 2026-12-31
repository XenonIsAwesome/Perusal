"""WF-12: submitting a review. Dry runs on corpus requests #1 and #9; everything that posts goes to a disposable request
the test makes (and removes). Weak tokens and failed publishes come from a stand-in in front of the real API."""

import json
import os
import ssl
import time
import urllib.parse
import urllib.request

from harness.context import workflow
from harness.mockhost import MockHost


def draft_notes(ctx, number):
    """The pending draft notes of a GitLab merge request."""
    project = urllib.parse.quote(ctx.forge.project, safe="")
    request = urllib.request.Request(f"{ctx.forge.api}/projects/{project}/merge_requests/{number}/draft_notes",
                                     headers={"PRIVATE-TOKEN": ctx.forge.token})
    context = ssl.create_default_context(cafile=os.environ.get("PERUSAL_CA_FILE"))
    with urllib.request.urlopen(request, timeout=60, context=context) as got:
        return json.load(got)


def posted(ctx, body):
    """How many comments of the request's threads hold `body`."""
    listed = ctx.cli_json("thread", "list", "--state", "all")
    return sum(body in comment["body"] for thread in listed for comment in thread["comments"])


@workflow("WF-12", forge=True)
def submitting(ctx):
    """Steps 1 to 6; step 6 (GitLab's bulk publish) runs with --forge gitlab."""
    github = ctx.forge.name == "github"
    tracker = "services/ingest/tracker.py"

    # step 1: preflight and dry runs on a numbered request
    ctx.record(1, "review open", "review", "open", ctx.url(1), timeout=300)
    ctx.record(1, "add a nit", "comment", "add", "--path", tracker, "--line", "1", "Nit.")
    ctx.record(1, "dry run", "submit", "--verdict", "comment", "--summary", "ok", "--dry-run",
               expect=[r"head_current", r"token", r"own_pr", r"drafts", r"progress", r"Nothing was posted"])
    ctx.record(1, "approve dry run", "submit", "--verdict", "approve", "--dry-run",
               expect_exit=6 if github else 0)
    if not github:
        ctx.record(1, "request changes dry run", "submit", "--verdict", "request-changes", "--summary", "no",
                   "--dry-run", expect_exit=2)
    ctx.check(len(ctx.cli_json("comment", "list")) == 1, "a dry run removed the draft")

    # step 2: what the host says about the token
    if github:
        for label, scopes, code in (("empty scopes header", "", 0), ("read-org only", "read:org", 4)):
            rule = ("GET", r"^/user$", None, {"X-OAuth-Scopes": scopes}, None)
            with MockHost(ctx.forge.api, [rule]) as mock:
                ctx.record(2, label, "submit", "--summary", "ok", "--dry-run", expect_exit=code,
                           env={"PERUSAL_API_BASE": mock.url},
                           expect=[r"does not report its scopes" if code == 0 else r"(?i)scope"])
    else:
        ctx.note(2, "token scopes", "the scopes header is GitHub's; see the --forge github run")

    # step 4: a head that moved on
    ctx.record(4, "open head", "review", "open", ctx.url(9), timeout=300)
    old = ctx.cli_json("commits", "list")[-1]["sha"]
    head = ctx.cli_json("review", "show")["head"]
    if old == head:
        old = ctx.cli_json("commits", "list")[0]["sha"]
    ctx.record(4, "pin an old head", "review", "open", ctx.url(9), "--head", old, timeout=300)
    ctx.shell(4, "submit refused", "perusal-cli submit --summary 'ok' < /dev/null", expect_exit=6,
              expect=[r"head_moved"])

    # step 5: a local review
    repo = ctx.corpus_clone()
    ctx.record(5, "open local", "review", "open", ".:corpus/pr/grouping", "--base", "corpus/trunk", cwd=repo)
    ctx.record(5, "local draft", "comment", "add", "A general note.", cwd=repo)
    ctx.record(5, "export", "submit", "--summary", "ok", "--out", ctx.path("review.md"), cwd=repo)
    ctx.terminal(5, "the export", ["cat", ctx.path("review.md")], expect=[r"# Review", r"A general note\."])

    # step 3: post on a request made for this test
    made = ctx.disposable()
    ctx.record(3, "review open disposable", "review", "open", made.url, timeout=300)
    path = next(f["path"] for f in ctx.cli_json("files", "--all") if f["status"] == "added")
    mark = f"qa {int(time.time())}"
    ctx.record(3, "draft", "comment", "add", "--path", path, "--line", "1", f"Submitted ({mark}).")
    ctx.shell(3, "without yes", f"perusal-cli submit --summary 'Summary {mark}' < /dev/null", expect_exit=7)
    if github:
        for verdict in ("approve", "request-changes"):
            ctx.record(3, f"own request {verdict}", "submit", "--verdict", verdict, "--summary", mark, "--yes",
                       expect_exit=6, expect=[r"(?i)own"])
    ctx.record(3, "submit", "submit", "--summary", f"Summary {mark}", "--keep-drafts", "--yes", timeout=300)
    ctx.check(len(ctx.cli_json("comment", "list")) == 1, "--keep-drafts removed the draft")
    ctx.record(3, "as the host shows it", "thread", "list", "--state", "all", expect=[mark])
    ctx.note(3, "in the app", "looking at the posted review in the desktop app is the GUI tests' part")

    # step 6: GitLab publishes draft notes, then approves
    if github:
        ctx.note(6, "gitlab publish", "bulk publish is GitLab's; see the --forge gitlab run")
        return
    ctx.record(6, "publish with approval", "submit", "--verdict", "approve", "--summary", f"Approved {mark}",
               "--yes", timeout=300)
    ctx.record(6, "draft again", "comment", "add", "--path", path, "--line", "1", f"Rolled back ({mark}).")
    before = len(ctx.cli_json("comment", "list"))
    fail = ("POST", r"/draft_notes/bulk_publish$", 500, {"Content-Type": "application/json"},
            {"message": "500 Internal Server Error"})
    with MockHost(ctx.forge.api, [fail]) as mock:
        ctx.record(6, "publish fails", "submit", "--summary", "x", "--yes", env={"PERUSAL_API_BASE": mock.url},
                   expect_exit=(5, 6), timeout=300)
    ctx.check(len(ctx.cli_json("comment", "list")) == before, "a failed publish lost drafts")
    ctx.check(draft_notes(ctx, made.number) == [], "a failed publish left draft notes on the host")
    # the rolled back drafts are still here, and submitting again posts each once
    ctx.record(6, "submit again", "submit", "--summary", f"Again {mark}", "--yes", timeout=300)
    ctx.check(posted(ctx, f"Rolled back ({mark}).") == 1, "the comment is not on the host exactly once")

    # a publish that takes only part: the host publishes the first note and says the bulk publish worked
    ctx.record(6, "a comment on a line", "comment", "add", "--path", path, "--line", "1", f"Taken ({mark}).")
    ctx.record(6, "a general comment", "comment", "add", f"Kept back ({mark}).")

    def only_the_first(_path):
        first = draft_notes(ctx, made.number)[0]["id"]
        made._call("PUT", f"/merge_requests/{made.number}/draft_notes/{first}/publish")
        return 204

    part = ("POST", r"/draft_notes/bulk_publish$", only_the_first, {}, None)
    with MockHost(ctx.forge.api, [part]) as mock:
        ctx.record(6, "publish takes part", "submit", "--yes", env={"PERUSAL_API_BASE": mock.url}, expect_exit=6,
                   timeout=300)
    left = [d["body"] for d in ctx.cli_json("comment", "list")]
    ctx.check(left == [f"Kept back ({mark})."], f"after a partial publish these drafts are left: {left}")
    ctx.record(6, "submit the rest", "submit", "--yes", timeout=300)
    for body in (f"Taken ({mark}).", f"Kept back ({mark})."):
        ctx.check(posted(ctx, body) == 1, f"{body!r} is on the host {posted(ctx, body)} times")

    ctx.record(6, "one more draft", "comment", "add", f"Then refused ({mark}).")
    refuse = ("POST", r"/approve$", 401, {"Content-Type": "application/json"}, {"message": "401 Unauthorized"})
    with MockHost(ctx.forge.api, [refuse]) as mock:
        ctx.record(6, "approval refused", "submit", "--verdict", "approve", "--summary", f"Refused {mark}", "--yes",
                   env={"PERUSAL_API_BASE": mock.url}, expect_exit=6, expect=[r"approval_refused"], timeout=300)
    ctx.check(ctx.cli_json("comment", "list") == [], "published drafts were kept after a refused approval")
