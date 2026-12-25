"""WF-03: the local branch review loop, offline on the fixture (the same SHAs as on the hosts)."""

import os
import subprocess

from harness.context import workflow

GROUPING = ".:corpus/pr/grouping"
MULTI = ".:corpus/pr/multi-commit"


def git(repo, *args):
    env = dict(os.environ, GIT_AUTHOR_NAME="QA", GIT_AUTHOR_EMAIL="qa@example.com",
               GIT_COMMITTER_NAME="QA", GIT_COMMITTER_EMAIL="qa@example.com")
    return subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True, text=True, env=env).stdout


@workflow("WF-03")
def local_branch_review(ctx):
    """Steps 1 to 6."""
    repo = ctx.corpus_clone()

    def cli(step, label, *args, **kwargs):
        return ctx.record(step, label, *args, cwd=repo, **kwargs)

    cli(1, "open grouping", "review", "open", GROUPING, "--base", "corpus/trunk")
    cli(1, "open multi commit", "review", "open", MULTI, "--base", "corpus/trunk")
    base = git(repo, "merge-base", "corpus/trunk", "corpus/pr/multi-commit").strip()
    cli(1, "show base", "review", "show", expect=[base[:7]])
    summary = ctx.cli_json("files", "summary", cwd=repo)
    total = summary["totals"]["files"]
    cli(1, "files summary", "files", "summary")
    cli(1, "filter and sort", "files", "--filter", "additions > 10", "--sort", "changed desc, path asc")
    cli(1, "batch next", "batch", "next")
    cli(1, "mark batch viewed", "viewed", "mark", "--batch")
    cli(1, "review list", "review", "list", expect=[r"corpus/pr/grouping", r"corpus/pr/multi-commit"])
    cli(1, "rename", "review", "rename", "my local review")
    cli(1, "show renamed", "review", "show", expect=[r"my local review"])

    files = ctx.cli_json("files", "--all", cwd=repo)
    ctx.check(len(files) == total, f"summary says {total} files, `files` lists {len(files)}")
    big = ctx.cli_json("files", "--filter", "additions > 10", "--sort", "changed desc, path asc", cwd=repo)
    ctx.check(big and all(f["additions"] > 10 for f in big), "the filter lets small files through")
    order = [(-(f["additions"] + f["deletions"]), f["path"]) for f in big]
    ctx.check(order == sorted(order), f"not sorted by changed desc, path asc: {order}")
    ctx.check(any(f["viewed"] for f in files), "`viewed mark --batch` marked nothing")

    # step 2: two drafts, a new commit that moves one line and rewrites the other, then reopen
    path = big[0]["path"]
    git(repo, "checkout", "-q", "corpus/pr/multi-commit")
    with open(os.path.join(repo, path)) as handle:
        lines = handle.read().split("\n")
    cli(2, "add draft", "comment", "add", "--path", path, "--line", "1", "Draft before the branch moves.")
    cli(2, "add draft on a line that will change", "comment", "add", "--path", path, "--line", "4",
        "Its line is rewritten.")
    cli(2, "mark file viewed", "viewed", "mark", path)
    lines[3] = "rewritten by the QA run"
    with open(os.path.join(repo, path), "w") as handle:
        handle.write("\n".join(["new first line", "new second line", *lines]))
    git(repo, "commit", "-qam", "qa: move the branch")
    cli(2, "files warns", "files", expect=[r"(?i)branch.*moved"])
    cli(2, "review check refused", "review", "check", expect_exit=2, expect=[r"local branch has no host"])
    cli(2, "review update refused", "review", "update", expect_exit=2)
    cli(2, "reopen", "review", "open", MULTI)
    cli(2, "drafts follow", "comment", "list", expect=[r"Draft before the branch moves"])
    after = {d["body"]: d for d in ctx.cli_json("comment", "list", cwd=repo)}
    moved, lost = after["Draft before the branch moves."], after["Its line is rewritten."]
    ctx.check(moved["start_line"] == 3 and not moved["stale"], f"the draft did not follow its line: {moved}")
    ctx.check(lost["stale"], f"the draft on a rewritten line is not marked stale: {lost}")
    again = ctx.cli_json("files", "--all", cwd=repo)
    ctx.check(not next(f for f in again if f["path"] == path)["viewed"], "the changed file kept its viewed mark")

    # step 3: the target branch moved and was merged into the branch: only the branch's own changes show
    before = {f["path"] for f in again}
    git(repo, "checkout", "-q", "corpus/trunk")
    with open(os.path.join(repo, "trunk-only.txt"), "w") as handle:
        handle.write("only on the target branch\n")
    git(repo, "add", "trunk-only.txt")
    git(repo, "commit", "-qm", "qa: move the target")
    git(repo, "checkout", "-q", "corpus/pr/multi-commit")
    git(repo, "merge", "-q", "--no-edit", "corpus/trunk")
    cli(3, "refresh after merge", "review", "open", MULTI)
    cli(3, "files after merge", "files", "--all", absent=[r"trunk-only"])
    merged = {f["path"] for f in ctx.cli_json("files", "--all", cwd=repo)}
    ctx.check(merged == before, f"the merge changed which files the review shows: {merged ^ before}")

    # step 4: the chosen base is remembered, also when it is not the one a new review would take
    git(repo, "branch", "qa-base", "corpus/trunk~1")
    cli(4, "choose another base", "review", "open", GROUPING, "--base", "qa-base", expect=[r"qa-base"])
    cli(4, "reopen without base", "review", "open", GROUPING, expect=[r"qa-base"], absent=[r"corpus/trunk"])

    # step 5
    cli(5, "review current", "review", "current", expect=[r"corpus/pr/grouping"])
    cli(5, "review use", "review", "use", GROUPING)
    cli(5, "review pin", "review", "pin")
    cli(5, "review unpin", "review", "unpin")
    cli(5, "review unuse", "review", "unuse")

    # step 6: submit, then discard and expire without a terminal or --yes
    cli(6, "use multi", "review", "use", MULTI)
    cli(6, "submit local", "submit", "--summary", "done", expect=[r"# Review: my local review", r"Draft before the branch moves"])
    cli(6, "use grouping", "review", "use", GROUPING)
    ctx.shell(6, "discard refused", "perusal-cli review discard < /dev/null", cwd=repo, expect_exit=7)
    ctx.shell(6, "expire refused", "sleep 2; perusal-cli review expire --days 0 < /dev/null", cwd=repo, expect_exit=7)
    ctx.check(len(ctx.cli_json("review", "list", "--status", "all", cwd=repo)) == 2, "a refused command removed reviews")
