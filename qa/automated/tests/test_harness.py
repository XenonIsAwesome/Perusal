"""Tests of the harness itself (no app, no forge): `python3 -m unittest discover -s qa/automated/tests`."""

import json
import os
import shutil
import struct
import sys
import tempfile
import unittest
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import pixels  # noqa: E402
import run  # noqa: E402
from harness import catalogue, context, forge, terminal  # noqa: E402

with open(run.CATALOGUE, encoding="utf-8") as handle:
    FLOWS = catalogue.parse(handle.read())


class Catalogue(unittest.TestCase):
    def test_reads_every_workflow(self):
        self.assertEqual(list(FLOWS), [f"WF-{n:02}" for n in range(1, len(FLOWS) + 1)])
        three = FLOWS["WF-03"]
        self.assertEqual((three.type, three.corpus, three.steps), ("terminal", (8, 24), 6))
        self.assertEqual(three.folder, "WF-03-local-branch-review-loop")

    def test_refuses_an_unknown_type(self):
        with self.assertRaises(ValueError):
            catalogue.parse("## WF-01: x\n\n- Type: web\n- Corpus: #1\n")

    def test_every_test_names_a_workflow_and_each_type_has_an_example(self):
        tests = run.load_tests()
        self.assertFalse(set(tests) - set(FLOWS))
        self.assertEqual({FLOWS[i].type for i in tests}, set(catalogue.TYPES))


class Selection(unittest.TestCase):
    def select(self, *argv):
        return run.select_ids(run.parser().parse_args(["run", *argv]), FLOWS)

    def test_by_id_type_or_all(self):
        self.assertEqual(self.select("wf-03", "WF-03"), (["WF-03"], True))
        ids, named = self.select("--type", "gui")
        self.assertTrue(ids and not named and all(FLOWS[i].type == "gui" for i in ids))
        self.assertEqual(len(self.select("--all")[0]), len(FLOWS))

    def test_refuses_nothing_both_or_unknown(self):
        for argv in ([], ["WF-03", "--all"], ["WF-99"]):
            with self.assertRaises(ValueError):
                self.select(*argv)


class Forges(unittest.TestCase):
    def test_github_from_the_environment(self):
        hub = forge.select("github", env={"GH_TOKEN": "t"})
        self.assertEqual(hub.request_url(4), "https://github.com/XenonIsAwesome/perusal-corpus/pull/4")
        self.assertEqual(hub.secrets, ["t"])

    def test_github_read_only_is_opt_in(self):
        self.assertFalse(forge.select("github", env={"GH_TOKEN": "t"}).read_only)
        hub = forge.select("github", env={"GH_TOKEN": "t", "PERUSAL_QA_GITHUB_READONLY": "1"})
        self.assertTrue(hub.read_only)
        ctx = context.Context.__new__(context.Context)
        ctx.forge = hub
        with self.assertRaises(context.ReadOnly):  # before anything is made on the host
            ctx.disposable()

    def test_gitlab_read_only_is_opt_in(self):
        env = {"GITLAB_URL": "https://gitlab.com", "GITLAB_TOKEN": "t", "GITLAB_PROJECT": "a/b"}
        self.assertFalse(forge.select("gitlab", env=env).read_only)
        self.assertTrue(forge.select("gitlab", env=dict(env, PERUSAL_QA_GITLAB_READONLY="1")).read_only)

    def test_a_read_only_token_is_not_a_failure_only_when_read_only(self):
        refusal = "echo 'the token lacks the `api` scope (it has: read_api)'; exit 4"
        with tempfile.TemporaryDirectory() as folder:
            ctx = context.Context.__new__(context.Context)
            ctx.info, ctx.sandbox, ctx.results = FLOWS["WF-12"], folder, folder
            ctx.env, ctx.artifacts, ctx._counts = dict(os.environ), [], {}
            os.mkdir(os.path.join(folder, "cwd"))
            ctx.forge = forge.Forge("gitlab", "https://gitlab.com/a/b", "secret-token")
            with self.assertRaises(context.CheckFailed):
                ctx.shell(1, "dry run", refusal)
            ctx.forge.read_only = True
            ctx.shell(1, "dry run", refusal, expect=[r"never printed"])
            with open(ctx.artifacts[-1]) as handle:
                self.assertIn("NOT CHECKED", handle.read())
            with self.assertRaises(context.ReadOnly):
                ctx.shell(1, "sign in", f": auth login; {refusal}")
            with self.assertRaises(context.CheckFailed):  # any other failure still counts
                ctx.shell(1, "other", "exit 4")

    def test_a_gui_workflow_stops_before_starting_on_a_read_only_gitlab(self):
        ctx = context.Context.__new__(context.Context)
        ctx.info = FLOWS["WF-25"]
        ctx.forge = forge.Forge("gitlab", "https://gitlab.com/a/b", "secret-token", read_only=True)
        with self.assertRaises(context.ReadOnly):
            ctx.app()
        with self.assertRaises(context.ReadOnly):
            ctx.sign_in()

    def test_a_rate_limit_is_waited_out_only_when_read_only(self):
        script = "if [ -e seen ]; then echo ok; else touch seen; echo 'rate limited, retry in 7s'; exit 5; fi"
        waits, real = [], context.time.sleep
        context.time.sleep = waits.append
        try:
            with tempfile.TemporaryDirectory() as folder:
                ctx = context.Context.__new__(context.Context)
                ctx.info, ctx.sandbox, ctx.results = FLOWS["WF-12"], folder, folder
                ctx.env, ctx.artifacts, ctx._counts = dict(os.environ), [], {}
                os.mkdir(os.path.join(folder, "cwd"))
                ctx.forge = forge.Forge("gitlab", "https://gitlab.com/a/b", "secret-token")
                with self.assertRaises(context.CheckFailed):  # posting could have happened: never repeated
                    ctx.shell(1, "once", script)
                os.remove(os.path.join(folder, "cwd", "seen"))
                ctx.forge.read_only = True
                self.assertIn("ok", ctx.shell(1, "again", script))
                self.assertEqual(waits, [8])
        finally:
            context.time.sleep = real

    def test_require_forge_fails_instead_of_skipping(self):
        args = run.parser().parse_args(["run", "WF-01", "--forge", "gitlab", "--require-forge", "--bin-dir", HERE])
        saved = {k: os.environ.pop(k) for k in list(os.environ) if k.startswith("GITLAB_")}
        real = run.os.path.isfile
        run.os.path.isfile = lambda path: True  # the binaries need not be built for this
        try:
            self.assertEqual(run.run(args, FLOWS, {}), 1)
        finally:
            run.os.path.isfile = real
            os.environ.update(saved)

    def test_gitlab_from_what_the_stack_sets(self):
        env = {"GITLAB_URL": "https://localhost:8929", "GITLAB_TOKEN": "t", "GITLAB_PROJECT": "root/perusal-corpus"}
        lab = forge.select("gitlab", env=env)
        self.assertEqual(lab.request_url(4), "https://localhost:8929/root/perusal-corpus/-/merge_requests/4")

    def test_unconfigured_forges_say_what_to_set(self):
        with self.assertRaisesRegex(forge.ForgeUnavailable, "PERUSAL_QA_GITHUB_TOKEN"):
            forge.select("github", env={})
        with self.assertRaisesRegex(forge.ForgeUnavailable, "gitlab_stack.py"):
            forge.select("gitlab", env={})
        with self.assertRaisesRegex(forge.ForgeUnavailable, "HTTPS"):
            forge.select("gitlab", env={"GITLAB_URL": "http://x", "GITLAB_TOKEN": "t", "GITLAB_PROJECT": "a/b"})

    def test_gitlab_numbers_follow_the_scenario_names(self):
        with tempfile.TemporaryDirectory() as corpus:
            for name, pulls in [("pulls.json", {"a": 1, "b": 2}), ("pulls.gitlab.json", {"a": 2, "b": 1})]:
                with open(os.path.join(corpus, name), "w") as handle:
                    json.dump({"pulls": pulls}, handle)
            self.assertEqual(forge.gitlab_numbers(corpus), {1: 2, 2: 1})
            self.assertEqual(forge.gitlab_numbers(os.path.join(corpus, "absent")), {})


class Outputs(unittest.TestCase):
    def test_plain_drops_escape_codes_and_overwritten_text(self):
        raw = "\x1b]0;title\x07\x1b[1;32mok\x1b[0m\r\n 10%\r100%  \r\n\x1b[?25h"
        self.assertEqual(terminal.plain(raw), "ok\n100%\n")

    def test_cast_output_keeps_only_what_was_written_to_the_screen(self):
        cast = '{"version": 2}\n[0.1, "o", "a"]\n[0.2, "i", "x"]\n[0.3, "o", "b"]\n'
        self.assertEqual(terminal.cast_output(cast), "ab")

    @unittest.skipUnless(shutil.which("asciinema"), "asciinema is not installed")
    def test_record_keeps_the_exit_code_and_refuses_a_printed_token(self):
        with tempfile.TemporaryDirectory() as folder:
            stem = os.path.join(folder, "step01-01-x")
            code, text = terminal.record(["sh", "-c", "echo plain; exit 7"], stem, dict(os.environ), folder, ["s3cret"])
            self.assertEqual((code, text), (7, "plain\n"))
            # a printed token fails the test that recorded it, and is not kept
            with self.assertRaises(terminal.SecretLeaked):
                terminal.record(["sh", "-c", "echo s3cret"], stem, dict(os.environ), folder, ["s3cret"])
            for suffix in (".txt", ".cast"):
                with open(stem + suffix) as handle:
                    self.assertNotIn("s3cret", handle.read())

    @unittest.skipUnless(shutil.which("asciinema"), "asciinema is not installed")
    def test_record_stops_a_command_that_hangs(self):
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaises(terminal.CommandTimeout):
                terminal.record(["sleep", "30"], os.path.join(folder, "s"), dict(os.environ), folder, timeout=2)


class Reuse(unittest.TestCase):
    def test_only_a_request_this_user_made_is_posted_on_again(self):
        from harness.disposable import _ours

        def pr(user="me", ref="corpus/pr/tmp-1", repo="o/corpus"):
            return {"user": {"login": user}, "head": {"ref": ref, "repo": {"full_name": repo}}}

        self.assertTrue(_ours(pr(), "tmp-1", "me", "o/corpus"))
        for other in (pr(user="someone"), pr(ref="feature"), pr(repo="someone/corpus"), {"user": None, "head": None}):
            self.assertFalse(_ours(other, "tmp-1", "me", "o/corpus"), other)


class Blocks(unittest.TestCase):
    def make(self, ident, **kwargs):
        sandbox = tempfile.TemporaryDirectory()
        self.addCleanup(sandbox.cleanup)
        return context.Context(FLOWS[ident], os.path.join(sandbox.name, "out"), sandbox.name, "/nowhere", None, **kwargs)

    def test_files_are_named_by_step_and_order(self):
        ctx = self.make("WF-03")
        names = [os.path.basename(ctx._stem(1, label)) for label in ("Review open!", "files summary")]
        self.assertEqual(names, ["step01-01-review-open", "step01-02-files-summary"])
        with self.assertRaises(context.CheckFailed):
            ctx._stem(7, "no such step")

    def test_a_test_records_only_what_its_type_allows(self):
        with self.assertRaises(context.CheckFailed):
            self.make("WF-03").app()
        with self.assertRaises(context.CheckFailed):
            self.make("WF-23").terminal(1, "x", ["true"])
        ctx = self.make("WF-21")
        ctx.artifacts = ["a.txt"]
        with self.assertRaises(context.CheckFailed):
            ctx.verify_artifacts()

    def test_the_users_own_settings_do_not_reach_a_test(self):
        os.environ["PERUSAL_DB"] = "/real.sqlite"
        self.addCleanup(os.environ.pop, "PERUSAL_DB")
        ctx = self.make("WF-03")
        self.assertNotIn("PERUSAL_DB", ctx.env)
        self.assertNotIn("GH_TOKEN", ctx.env)
        self.assertTrue(ctx.env["PERUSAL_HOME"].startswith(ctx.sandbox))

    def test_git_gets_the_forge_token_from_the_environment_only(self):
        ctx = self.make("WF-08", forge=forge.Forge("gitlab", "https://lab:8929/a/b", "s3cret"))
        with open(os.path.join(ctx.env["HOME"], ".gitconfig")) as handle:
            written = handle.read()
        self.assertIn('[credential "https://lab:8929"]', written)
        self.assertNotIn("s3cret", written)


def write_png(path, rows):
    """An 8-bit RGB PNG of `rows`, each a list of "#rrggbb"."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    raw = b"".join(b"\0" + b"".join(bytes.fromhex(c[1:]) for c in row) for row in rows)
    header = struct.pack(">IIBBBBB", len(rows[0]), len(rows), 8, 2, 0, 0, 0)
    with open(path, "wb") as handle:
        handle.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw))
                     + chunk(b"IEND", b""))


class Pixels(unittest.TestCase):
    GREEN, BLUE, DARK = "#3fb950", "#2f81f7", "#0d1117"

    def setUp(self):
        self.folder = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.folder)
        write_png(os.path.join(self.folder, "shot.png"), [[self.GREEN, self.DARK], [self.DARK, self.BLUE]])

    def check(self, spots):
        with open(os.path.join(self.folder, pixels.MANIFEST), "w") as handle:
            json.dump({"shot.png": spots}, handle)
        return pixels.check_folder(self.folder)

    def test_the_right_colours_pass(self):
        checked, wrong = self.check([pixels.at(0, 0, self.GREEN), pixels.at(1, 1, self.BLUE),
                                     pixels.has((0, 0, 2, 2), self.DARK, least=2),
                                     pixels.lacks((0, 0, 2, 1), self.BLUE)])
        self.assertEqual((checked, wrong), (1, []))

    def test_a_wrong_colour_fails_each_kind_of_spot(self):
        for spot in (pixels.at(0, 0, self.BLUE), pixels.has((0, 0, 2, 2), "#f85149"),
                     pixels.has((0, 0, 2, 2), self.DARK, least=3), pixels.lacks((0, 0, 2, 2), self.GREEN)):
            checked, wrong = self.check([spot])
            self.assertEqual((checked, len(wrong)), (1, 1), spot)
            self.assertEqual(pixels.main(["check", self.folder]), 1, spot)

    def test_a_screenshot_without_spots_or_a_folder_without_any_fails(self):
        self.assertEqual(len(self.check([])[1]), 1)
        os.remove(os.path.join(self.folder, pixels.MANIFEST))
        self.assertEqual(pixels.main(["check", self.folder]), 1)


class Committed(unittest.TestCase):
    """The screenshots kept in the repository are what the gui tests saw when they passed."""

    KEPT = os.path.join(os.path.dirname(HERE), "screenshots")

    def test_every_gui_workflow_has_them_for_both_forges(self):
        for name in ("github", "gitlab"):
            for flow in (f for f in FLOWS.values() if f.type == "gui"):
                folder = os.path.join(self.KEPT, name, flow.folder)
                pictures = {n for n in os.listdir(folder) if n.endswith(".png")}
                with open(os.path.join(folder, pixels.MANIFEST), encoding="utf-8") as handle:
                    self.assertEqual(set(json.load(handle)), pictures, folder)
                steps = {int(n[4:6]) for n in pictures}
                self.assertEqual(steps, set(range(1, flow.steps + 1)), folder)

    def test_they_pass_their_pixel_checks(self):
        checked, wrong = pixels.check_folder(self.KEPT)
        self.assertTrue(checked)
        self.assertEqual(wrong, [])


class Writes(unittest.TestCase):
    def test_only_the_local_gitlab_is_written_to_unless_asked(self):
        hub = forge.select("github", env={"GH_TOKEN": "t"})
        lab = forge.select("gitlab", env={"GITLAB_URL": "https://localhost:8929", "GITLAB_TOKEN": "t",
                                          "GITLAB_PROJECT": "root/perusal-corpus"})
        before = os.environ.pop("PERUSAL_QA_GITHUB_WRITES", None)
        self.addCleanup(lambda: before is None or os.environ.__setitem__("PERUSAL_QA_GITHUB_WRITES", before))
        may = lambda chosen: context.Context.may_write(type("C", (), {"forge": chosen})())
        self.assertEqual((may(None), may(hub), may(lab)), (False, False, True))
        os.environ["PERUSAL_QA_GITHUB_WRITES"] = "1"
        self.addCleanup(os.environ.pop, "PERUSAL_QA_GITHUB_WRITES", None)
        self.assertTrue(may(hub))
        read_only = forge.select("github", env={"GH_TOKEN": "t", "PERUSAL_QA_GITHUB_READONLY": "1"})
        self.assertFalse(may(read_only))

if __name__ == "__main__":
    unittest.main()
