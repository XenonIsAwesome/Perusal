"""WF-05: the filter language, sorting, saved views and presets, and files that do not parse."""

import os
import re

from harness.context import workflow


@workflow("WF-05", forge=True)
def filters_and_presets(ctx):
    """Steps 1 to 4."""
    ctx.record(1, "review open", "review", "open", ctx.url(21), timeout=300)
    ctx.record(1, "filter fields", "filter", "fields", expect=[r"changed", r"status"])
    ctx.record(1, "filter check bad", "filter", "check", "bogus >", expect_exit=2, expect=[r"\^"])
    ctx.record(1, "filter test", "filter", "test", 'status == "modified" && changed > 10')
    ctx.record(1, "content filter", "files", "--filter", 'content ~ "TODO"')
    ctx.record(1, "top and sort", "files", "--filter", "top(10, changed)", "--sort", "changed desc, path asc")
    top = ctx.cli_json("files", "--filter", "top(10, changed)", "--sort", "changed desc, path asc")
    order = [(-(f["additions"] + f["deletions"]), f["path"]) for f in top]
    # top(n, x) keeps every file at least as large as the nth largest, so ties come along
    changes = sorted((f["additions"] + f["deletions"] for f in ctx.cli_json("files", "--all")), reverse=True)
    wanted = sum(c >= changes[9] for c in changes)
    ctx.check(len(top) == wanted and order == sorted(order), f"top()/sort wrong ({wanted} wanted): {order}")
    again = ctx.cli_json("files", "--filter", "top(10, changed)", "--sort", "changed desc, path asc")
    ctx.check(again == top, "the same query gave another order")
    ctx.record(1, "hide ws and noisy", "files", "--hide-ws", "--exclude-noisy", absent=[r"(?i)\.lock\b", r"\.min\."])

    total = len(ctx.cli_json("files", "--all"))
    ctx.record(2, "save global", "preset", "save", "big", "--filter", "changed > 100", "--sort", "changed desc",
               "--global")
    ctx.record(2, "save project", "preset", "save", "mine", "--filter", "!viewed", "--project")
    ctx.record(2, "preset list", "preset", "list", expect=[r"big", r"mine"])
    ctx.record(2, "files with preset", "files", "--preset", "big")
    big = ctx.cli_json("files", "--preset", "big")
    ctx.check(all(f["additions"] + f["deletions"] > 100 for f in big) and len(big) < total, "--preset big")
    ctx.record(2, "review view", "review", "view", "--filter", "!viewed", "--sort", "path asc")
    ctx.record(2, "files saved", "files", "--saved")
    ctx.check(len(ctx.cli_json("files", "--all")) == total, "a saved view or preset applied without being named")

    ctx.record(3, "preset show", "preset", "show", "big", expect=[r"changed > 100"])
    ctx.record(3, "preset apply", "preset", "apply", "big")
    ctx.record(3, "preset default global", "preset", "default", "big")
    ctx.record(3, "preset default project", "preset", "default", "mine", "--project")
    ctx.record(3, "preset default", "preset", "default", expect=[r"mine"])
    ctx.record(3, "preset resolve", "preset", "resolve", expect=[r"mine"])
    ctx.record(3, "files default", "files", "--preset", "default")
    ctx.check(len(ctx.cli_json("files", "--preset", "default")) == total, "the project default did not win")
    ctx.record(3, "preset delete", "preset", "delete", "big", "--yes")
    ctx.record(3, "filter functions", "filter", "functions", expect=[r"top"])
    ctx.record(3, "filter suggest", "filter", "suggest", "cha", expect=[r"changed"])
    ctx.record(3, "filter reference", "filter", "reference", expect=[r"changed", r"top"])

    # step 4: files that do not parse are reported and left alone
    config = os.path.join(ctx.env["XDG_CONFIG_HOME"], "perusal")
    os.makedirs(config, exist_ok=True)
    presets = os.path.join(config, "presets.toml")
    with open(presets) as handle:
        good = handle.read()
    with open(presets, "w") as handle:
        handle.write("# a comment of mine\nunknown_key = 1\n" + good)
    ctx.record(4, "save keeps unknown", "preset", "save", "third", "--filter", "viewed", "--global")
    with open(presets) as handle:
        saved = handle.read()
    ctx.check("# a comment of mine" in saved and "unknown_key = 1" in saved, f"lost on save: {saved}")

    breaks = {"presets.toml": ["preset", "save", "broken", "--filter", "viewed", "--global"],
              "settings.toml": ["config", "set", "theme", "light"]}
    ctx.note(4, "ui state", "ui_state.toml holds only the desktop app's My reviews filters; perusal-cli never writes it, "
             "and a saved review view lives in the database")
    for name, command in breaks.items():
        path = os.path.join(config, name)
        before = None
        if os.path.exists(path):
            with open(path) as handle:
                before = handle.read()
        with open(path, "w") as handle:
            handle.write("this is = = not toml\n")
        ctx.record(4, f"broken {name}", *command, expect_exit=(1, 2), expect=[re.escape(name)])
        with open(path) as handle:
            ctx.check(handle.read() == "this is = = not toml\n", f"{name} was overwritten")
        os.remove(path)
        if before is not None:
            with open(path, "w") as handle:
                handle.write(before)

