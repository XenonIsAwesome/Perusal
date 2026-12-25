"""A terminal test on the selected forge: the same commands against GitHub or the local GitLab."""

from harness.context import workflow


@workflow("WF-08", forge=True)
def read_the_small_request(ctx):
    """Step 1: open corpus request #1 and read it unified, split and as JSON."""

    def cli(label, *args, **kwargs):
        return ctx.terminal(1, label, ["perusal-cli", *args], **kwargs)

    cli("review open", "review", "open", ctx.url(1), timeout=300)
    cli("diff", "diff", expect=[r"services/ingest/(test_)?tracker\.py", r"(?m)^@@ "])  # the current batch only
    cli("diff split", "diff", "--format", "split", expect=[r"tracker\.py"])
    cli("diff json", "diff", "--json", expect=[r'"ok":\s*true'])
