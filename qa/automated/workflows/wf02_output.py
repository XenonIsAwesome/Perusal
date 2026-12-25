"""WF-02: paging and reshaping output, colour and pager, exit codes, signals, stdin and the old aliases."""

import json
import os

from harness.context import NEEDS_WRITE, workflow


def screen(ctx, stem_suffix):
    """The raw bytes a recorded command wrote, escape codes included."""
    cast = next(a for a in ctx.artifacts if a.endswith(f"{stem_suffix}.cast"))
    with open(cast) as handle:
        return "".join(json.loads(line)[2] for line in handle.read().splitlines()[1:])


@workflow("WF-02", forge=True)
def output_exit_codes_and_signals(ctx):
    """Steps 1 to 5."""
    url = ctx.url(7)
    ctx.record(1, "review open huge", "review", "open", url, timeout=900)
    ctx.record(1, "files page", "files", "--limit", "5", "--offset", "5")
    ctx.record(1, "files count", "files", "--count", expect=[r"(?m)^10000$"])
    ctx.record(1, "files json", "files", "--json", "--fields", "path,additions", "--limit", "3",
               expect=[r'"schema":\s*1', r'"ok":\s*true', r'"data"'])
    ctx.record(1, "files jsonl", "files", "--jsonl", "--limit", "3")
    first = [f["path"] for f in ctx.cli_json("files", "--limit", "5", "--offset", "0")]
    second = [f["path"] for f in ctx.cli_json("files", "--limit", "5", "--offset", "5")]
    ctx.check(len(second) == 5 and not set(first) & set(second), f"pages overlap: {first} {second}")

    # step 2: colour and the pager only on a terminal
    pager = {"PAGER": "echo PAGER-RAN; cat"}
    ctx.record(2, "terminal", "files", "--limit", "60", env=pager, expect=[r"PAGER-RAN"])
    ctx.check("\x1b[" in screen(ctx, "-terminal"), "no colour on a terminal")
    ctx.shell(2, "piped", "perusal-cli files --limit 60 | cat", env=pager, absent=[r"PAGER-RAN"])
    ctx.check("\x1b[" not in screen(ctx, "-piped"), "colour in piped output")
    ctx.shell(2, "color always piped", "perusal-cli files --limit 3 --color always | cat")
    ctx.check("\x1b[" in screen(ctx, "-color-always-piped"), "`--color always` did not colour")
    ctx.record(2, "color never", "files", "--limit", "3", "--color", "never")
    ctx.check("\x1b[" not in screen(ctx, "-color-never"), "`--color never` coloured")
    ctx.record(2, "no pager", "files", "--limit", "60", "--no-pager", env=pager, absent=[r"PAGER-RAN"])
    ctx.record(2, "pager that does not exist", "files", "--limit", "60", env={"PAGER": "no-such-pager"},
               expect=[r"records/"])

    # step 3: errors
    ctx.record(3, "review open small", "review", "open", ctx.url(1), timeout=300)
    ctx.record(3, "unknown review", "review", "show", "#999", expect_exit=3,
               expect=[r"(?i)review list|review open"])
    ctx.record(3, "bad filter", "files", "--filter", "bogus >", expect_exit=2,
               expect=[r"unknown field .bogus.", r"next: "])
    refused = ctx.shell(3, "submit without yes", f"perusal-cli submit -r {ctx.url(1)} --summary ok < /dev/null",
                        expect_exit=7, expect=[r"--yes"])
    # a read-only token is refused before the question of a terminal comes up
    ctx.check(NEEDS_WRITE in refused or refused.count("stdin is not a terminal") == 1, "the refusal is not printed exactly once")

    # step 4: signals and empty stdin
    wait = f"perusal-cli ci wait {ctx.url(12)} --timeout 5m"  # that request stays pending
    for name, code in (("INT", 130), ("TERM", 143), ("HUP", 129)):
        ctx.shell(4, f"sig{name} ci wait", f"timeout --preserve-status -s {name} 6 {wait}", expect_exit=code)
    # an open stopped half way, in a home of its own: what it leaves must be nothing, and the next open must work
    home = ctx.env["PERUSAL_HOME"]

    def saved_in_other():
        ctx.env["PERUSAL_HOME"] = ctx.path("other")
        try:
            return ctx.cli_json("review", "list", "--status", "all")
        finally:
            ctx.env["PERUSAL_HOME"] = home

    ctx.shell(4, "interrupted open", f"rm -rf other && mkdir other && PERUSAL_HOME=$PWD/other "
                                      f"timeout --preserve-status -s INT 1 perusal-cli review open {url}",
              expect_exit=130)
    ctx.check(saved_in_other() == [], f"the interrupted open saved a review: {saved_in_other()}")
    ctx.shell(4, "open after interrupt", f"PERUSAL_HOME=$PWD/other perusal-cli review open {url}", timeout=900,
              expect=[r"files\s+10,000"])
    ctx.check(len(saved_in_other()) == 1, "the open after the interrupt did not save one review")
    ctx.shell(4, "empty stdin body", "printf '' | perusal-cli comment add --body-file -", expect_exit=2,
              expect=[r"needs text"])
    ctx.check(not ctx.cli_json("comment", "list"), "an empty comment was saved")

    # step 5: the old aliases
    repo = ctx.corpus_clone()
    ctx.record(5, "files alias", "files", repo, "corpus/pr/grouping", "--base", "corpus/trunk", expect=[r"-r <REPO>:<BRANCH> files"])
    ctx.record(5, "mr alias", "mr", ctx.url(1), expect=[r"perusal-cli mr show"], timeout=300)
