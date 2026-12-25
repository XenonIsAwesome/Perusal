#!/usr/bin/env python3
"""Runs the automated QA workflows of `qa/catalogue.md`. See `qa/automated/README.md`.

    run.py list                          every workflow, its type and whether it is automated
    run.py run WF-03 [WF-21 ...]         the named workflows
    run.py run --type terminal           every workflow of a type
    run.py run --all                     everything
    run.py setup-corpus [DIR]            build the local corpus fixture (and clone it to DIR)

Exit: 0 all that ran passed; 1 a test failed; 2 wrong usage; 3 a named workflow could not run (or, with
--fail-on-skip, anything was skipped).
"""

import argparse
import importlib
import json
import os
import pkgutil
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import traceback

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)

from harness import catalogue, context, forge, gui, snapshots  # noqa: E402
from harness.corpus import Corpus, CorpusError  # noqa: E402

CATALOGUE = os.path.join(ROOT, "qa", "catalogue.md")


def load_tests():
    import workflows

    for module in pkgutil.iter_modules(workflows.__path__):
        importlib.import_module(f"workflows.{module.name}")
    return context.TESTS


def parser():
    top = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = top.add_subparsers(dest="command", required=True)
    commands.add_parser("list")
    setup = commands.add_parser("setup-corpus")
    setup.add_argument("directory", nargs="?")
    run = commands.add_parser("run")
    run.add_argument("ids", nargs="*", metavar="WF-NN")
    run.add_argument("--type", choices=catalogue.TYPES)
    run.add_argument("--all", action="store_true")
    run.add_argument("--forge", choices=forge.NAMES, default=os.environ.get("PERUSAL_QA_FORGE", "github"))
    run.add_argument("--results", default=os.environ.get("PERUSAL_QA_RESULTS", os.path.join(HERE, "results")))
    run.add_argument("--bin-dir", default=os.environ.get("PERUSAL_QA_BIN_DIR"),
                     help="folder with `perusal` and `perusal-cli` (default: target/debug)")
    run.add_argument("--save-screenshots", metavar="DIR",
                     help="also copy the screenshots and pixel spots of passing workflows to DIR/<forge>/ "
                          "(the committed ones are in qa/automated/screenshots)")
    run.add_argument("--build", action="store_true", help="cargo build both binaries first")
    run.add_argument("--snapshots", default=os.environ.get("PERUSAL_QA_SNAPSHOTS"), metavar="DIR",
                     help="also save the text snapshots of terminal workflows under DIR/<forge>/ (committed: "
                          "qa/automated/snapshots)")
    run.add_argument("--require-forge", action="store_true",
                     help="for CI: fail at once if the forge is not configured, instead of skipping its workflows")
    run.add_argument("--fail-on-skip", action="store_true", help="for CI: a skipped workflow fails the run")
    for command in (setup, run):
        command.add_argument("--corpus", default=os.environ.get("PERUSAL_QA_CORPUS"),
                             help="a perusal-corpus checkout (default: cloned into .cache)")
        command.add_argument("--cache", default=os.path.join(HERE, ".cache"))
    return top


def select_ids(args, flows):
    """`(ids, named)`: what to run, and whether the person named them one by one."""
    chosen = [bool(args.ids), bool(args.type), args.all]
    if sum(chosen) != 1:
        raise ValueError("give workflow ids, or --type, or --all")
    if args.ids:
        ids = [i.upper() for i in args.ids]
        unknown = [i for i in ids if i not in flows]
        if unknown:
            raise ValueError(f"not in qa/catalogue.md: {', '.join(unknown)}")
        return list(dict.fromkeys(ids)), True
    return [i for i, w in flows.items() if args.all or w.type == args.type], False


def run_one(info, test, args, bin_dir, corpus, selected_forge, forge_problem):
    """`(status, detail)` with status "pass", "fail" or "skip"."""
    folder = os.path.join(args.results, args.forge, info.folder)
    shutil.rmtree(folder, ignore_errors=True)  # never leave the files of an older run beside new ones
    if test is None:
        return "skip", "not automated yet"
    if test.forge and forge_problem:
        return "skip", forge_problem
    missing = gui.missing_tools(info.type)
    if missing:
        return "fail", f"missing programs: {', '.join(missing)} (see qa/automated/README.md)"
    with tempfile.TemporaryDirectory(prefix="perusal-qa-", ignore_cleanup_errors=True) as sandbox:
        ctx = context.Context(info, folder, sandbox, bin_dir, corpus, selected_forge if test.forge else None)
        try:
            test.run(ctx)
            ctx.verify_artifacts()
            if args.save_screenshots and ctx.spots:
                save_screenshots(folder, os.path.join(args.save_screenshots, args.forge, info.folder))
            notes = "".join(f"; NOT CHECKED: {note}" for note in ctx.notes)
            return "pass", f"{len(ctx.artifacts)} files in {folder}{notes}"
        except context.ReadOnly as stop:  # not every artifact of the type may exist yet
            os.makedirs(folder, exist_ok=True)
            with open(os.path.join(folder, "read-only.txt"), "w") as handle:
                handle.write(f"NOT RUN: the steps from the first post on: {stop}\n")
            return "pass", f"stopped before posting: {stop}; {len(ctx.artifacts)} files in {folder}"
        except Exception as error:  # one broken workflow must not stop the others
            os.makedirs(folder, exist_ok=True)
            detail = context.terminal.redact(traceback.format_exc(), ctx.secrets)
            with open(os.path.join(folder, "failure.txt"), "w") as handle:
                handle.write(detail)
            return "fail", context.terminal.redact(f"{type(error).__name__}: {error}", ctx.secrets)
        finally:
            ctx.close()
            if args.snapshots and info.type == "terminal":
                saved = os.path.join(args.snapshots, args.forge, info.folder)
                snapshots.save(folder, saved, {sandbox: "$SANDBOX", os.path.abspath(args.cache): "$CACHE",
                                               ROOT: "$PERUSAL"}, ctx.secrets)


def save_screenshots(results, kept):
    shutil.rmtree(kept, ignore_errors=True)
    shutil.copytree(results, kept, ignore=shutil.ignore_patterns("*.log", "*.txt", "*.cast"))


def run(args, flows, tests):
    try:
        ids, named = select_ids(args, flows)
    except ValueError as error:
        print(error, file=sys.stderr)
        return 2
    if args.build:
        subprocess.run(["cargo", "build", "-p", "perusal-ui", "-p", "perusal-cli"], cwd=ROOT, check=True)
    target = os.environ.get("CARGO_TARGET_DIR", os.path.join(ROOT, "target"))
    bin_dir = os.path.abspath(args.bin_dir or os.path.join(target, "debug"))
    needed = ["perusal-cli"] + (["perusal"] if any(flows[i].type != "terminal" for i in ids) else [])
    absent = [b for b in needed if not os.path.isfile(os.path.join(bin_dir, b))]
    if absent:
        print(f"{', '.join(absent)} not in {bin_dir}: pass --build or --bin-dir", file=sys.stderr)
        return 2
    corpus = Corpus(args.cache, args.corpus)
    selected, problem = None, None
    try:
        selected = forge.select(args.forge, corpus_dir=corpus.source)
    except forge.ForgeUnavailable as error:
        problem = str(error)
        if args.require_forge:
            print(problem, file=sys.stderr)
            return 1

    results = []
    for ident in ids:
        info, started = flows[ident], time.monotonic()
        status, detail = run_one(info, tests.get(ident), args, bin_dir, corpus, selected, problem)
        seconds = round(time.monotonic() - started, 1)
        results.append({"id": ident, "type": info.type, "status": status, "detail": detail, "seconds": seconds})
        print(f"{status.upper():4} {ident} [{info.type}] {info.title} ({seconds} s): {detail}", flush=True)

    os.makedirs(os.path.join(args.results, args.forge), exist_ok=True)
    with open(os.path.join(args.results, args.forge, "summary.json"), "w") as handle:
        json.dump({"forge": args.forge, "results": results}, handle, indent=2)
        handle.write("\n")
    count = {s: sum(r["status"] == s for r in results) for s in ("pass", "fail", "skip")}
    print(f"{count['pass']} passed, {count['fail']} failed, {count['skip']} skipped (forge: {args.forge})")
    if count["fail"]:
        return 1
    if count["skip"] and (named or args.fail_on_skip):
        return 3
    return 0


def interrupted(*_):
    """A cancelled CI job sends SIGTERM: unwind as for Ctrl+C, so the app and Xvfb are stopped."""
    raise KeyboardInterrupt


def main(argv=None):
    signal.signal(signal.SIGTERM, interrupted)
    args = parser().parse_args(argv)
    with open(CATALOGUE, encoding="utf-8") as handle:
        flows = catalogue.parse(handle.read())
    if args.command == "setup-corpus":
        corpus = Corpus(args.cache, args.corpus)
        try:
            print(f"fixture: {corpus.build()}")
            if args.directory:
                print(f"clone:   {corpus.clone(os.path.abspath(args.directory))}")
        except CorpusError as error:
            print(error, file=sys.stderr)
            return 1
        return 0
    tests = load_tests()
    unknown = sorted(set(tests) - set(flows))
    if unknown:
        print(f"tests for workflows that are not in qa/catalogue.md: {', '.join(unknown)}", file=sys.stderr)
        return 2
    if args.command == "list":
        for ident, info in flows.items():
            test = tests.get(ident)
            state = "-" if test is None else ("automated, needs a forge" if test.forge else "automated, offline")
            print(f"{ident}  {info.type:8}  {state:25}  {info.title}")
        return 0
    return run(args, flows, tests)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(130)
