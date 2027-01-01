"""WF-15: the AI commands and what the agent is given. No model is called: the agent is the CLI tests' stand-in
(`crates/cli/tests/fixtures/fake_agent.sh`), which records its environment, arguments and working folder."""

import json
import os
import shutil
import subprocess
import time

from harness.context import workflow

SEARCH = "services/ingest/search.py"
HERE = os.path.dirname(os.path.abspath(__file__))
FAKE = os.path.join(HERE, "..", "..", "..", "crates", "cli", "tests", "fixtures", "fake_agent.sh")


class Fake:
    def __init__(self, folder):
        os.makedirs(folder, exist_ok=True)
        self.folder = folder
        self.path = os.path.join(folder, "fake_agent.sh")
        shutil.copy(FAKE, self.path)
        os.chmod(self.path, 0o755)

    def say(self, name, text):
        with open(os.path.join(self.folder, name), "w") as handle:
            handle.write(text)

    def read(self, name):
        try:
            with open(os.path.join(self.folder, name)) as handle:
                return handle.read()
        except FileNotFoundError:
            return ""

    def forget(self, *names):
        for name in names:
            if os.path.exists(os.path.join(self.folder, name)):
                os.remove(os.path.join(self.folder, name))


def findings(*found):
    return "Here is what I found:\n" + json.dumps(
        [{"file": SEARCH, "start_line": line, "end_line": line, "severity": severity, "body": body}
         for line, severity, body in found])


def alive(pid):
    try:
        with open(f"/proc/{pid}/stat") as handle:
            return handle.read().split(") ")[1][0] != "Z"
    except OSError:
        return False


@workflow("WF-15", forge=True)
def ai_commands(ctx):
    """Steps 1 to 6 with a stand-in agent; steps 7 and 8 need the real agents."""
    fake = Fake(os.path.join(ctx.sandbox, "fake"))

    # step 1
    ctx.record(1, "agents", "ai", "agents", expect=[r"claude", r"gemini", r"codex", r"opencode"])
    ctx.record(1, "models", "ai", "models", "claude")
    ctx.record(1, "prompts", "ai", "prompts", "list", expect=[r"review"])
    for key, value in (("agent", "codex"), ("agent_path", fake.path), ("model", "m-qa"), ("effort", "high")):
        ctx.record(1, f"set {key}", "config", "set", key, value)

    # step 2
    ctx.record(2, "review open", "review", "open", ctx.url(26), timeout=300)
    fake.say("answer", findings((3, "major", "SQL injection (qa)"), (10, "nit", "naming (qa)")))
    ctx.record(2, "ai review", "ai", "review", "--min-severity", "minor", "--dedupe", expect=[r"(?i)draft"])
    ctx.record(2, "drafts are AI tagged", "comment", "list", "--ai", expect=[r"SQL injection"], absent=[r"naming"])
    given = fake.read("env")
    ctx.check(ctx.forge.token not in given and "PERUSAL_TOKEN" not in given, "the agent was given the token")
    args = fake.read("args")
    ctx.check("m-qa" in args and "high" in args, f"model and effort did not follow the settings: {args[:200]}")
    ctx.check("search.py" in fake.read("files") or "services" in fake.read("files"), "no snapshot of the code")
    ctx.check(".git\n" not in fake.read("files"), "the snapshot has a .git folder")
    fake.say("answer", "No. The query is built from user input.")
    ctx.record(2, "ask as draft", "ai", "ask", "Is this safe?", "--path", SEARCH, "--lines", "1-20", "--as-draft",
               expect=[r"built from user input"])
    ctx.check(len(ctx.cli_json("comment", "list", "--ai")) == 2, "the answer did not become an AI draft")
    ctx.record(2, "own draft", "comment", "add", "--path", SEARCH, "--line", "5", "Mine (qa).")
    fake.say("answer", findings((12, "blocker", "off by one (qa)")))
    ctx.record(2, "review replace", "ai", "review", "--replace")
    bodies = [d["body"] for d in ctx.cli_json("comment", "list")]
    ctx.check(len(bodies) == 2 and "Mine (qa)." in bodies and any("off by one" in b for b in bodies),
              f"--replace left {bodies}")
    ctx.record(2, "the review has its own chat", "ai", "chat", "show", expect=[r"AI review added"],
               absent=[r"Is this safe"])
    ctx.record(2, "prompt only", "ai", "review", "--prompt-only", expect=[r"search\.py"])

    # step 3
    fake.forget("calls")
    fake.say("answer.1", '{"filter": "bogus >"}')
    fake.say("answer.2", '{"filter": "additions > 10 && !viewed"}')
    ctx.record(3, "generate filter", "ai", "generate", "filter", "big unviewed Python files", "--apply",
               expect=[r"additions > 10"])
    ctx.check(fake.read("calls").strip() == "2", "an invalid answer was not asked for once more")
    fake.forget("calls", "answer.1", "answer.2")
    fake.say("answer", '{"sort": "changed desc"}')
    ctx.record(3, "generate sort", "ai", "generate", "sort", "largest changes first", expect=[r"changed desc"])
    fake.say("answer", '{"label": "Go with tests (qa)", "pattern": "^(?P<stem>.+?)(_test)?\\\\.go$"}')
    ctx.record(3, "generate rule", "ai", "generate", "rule", "group Go files with their tests", "--apply",
               expect=[r"Go with tests \(qa\)"])
    ctx.check("Go with tests (qa)" in json.dumps(ctx.cli_json("config", "list")), "the rule was not saved")
    fake.forget("calls")
    fake.say("answer", "I could not do that.")
    ctx.record(3, "generate fails", "ai", "generate", "filter", "nonsense", expect_exit=8, expect=[r"agent_failed"])

    # step 4: timeout, Ctrl+C (SIGINT) and no agent
    drafts = ctx.cli_json("comment", "list")
    fake.say("mode", "sleep")
    for label, script, limit in (("timeout", "perusal-cli ai review --timeout 1s", 60),
                                 ("interrupted", "timeout --preserve-status -s INT 3 perusal-cli ai review", 60)):
        fake.forget("child")
        ctx.shell(4, label, script, expect_exit=8, expect=[r"agent_failed"], timeout=limit)
        time.sleep(1)
        child = fake.read("child").strip()
        state = child and alive(child) and open(f"/proc/{child}/status").read()[:200]
        ctx.check(child and not alive(child), f"{label}: the agent's child process is still running: {child} {state}")
    fake.forget("mode")
    ctx.check(ctx.cli_json("comment", "list") == drafts, "a stopped run changed the drafts")
    ctx.cli("config", "set", "agent_path", os.path.join(ctx.sandbox, "no-such-agent"))
    ctx.record(4, "missing agent", "ai", "review", expect_exit=8, expect=[r"agent_missing"])
    ctx.cli("config", "set", "agent_path", fake.path)

    # step 5: from inside a snapshot folder, and a branch that tracks the marker file
    fake.say("answer", "All good.")
    fake.say("bin", os.path.join(ctx.bin_dir, "perusal-cli"))
    fake.say("mode", "nested")
    ctx.record(5, "ask that starts another ai", "ai", "ask", "Anything?")
    ctx.check(fake.read("nested.code").strip() == "8", f"ai ran inside a snapshot: {fake.read('nested.out')[:300]}")
    ctx.terminal(5, "what the nested run said", ["cat", os.path.join(fake.folder, "nested.out")])
    fake.forget("mode")
    repo = ctx.corpus_clone()
    env = dict(os.environ, GIT_AUTHOR_NAME="QA", GIT_AUTHOR_EMAIL="qa@example.com", GIT_COMMITTER_NAME="QA",
               GIT_COMMITTER_EMAIL="qa@example.com")

    def git(*args):
        subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True, env=env)

    git("checkout", "-q", "corpus/pr/grouping")
    victim = os.path.join(ctx.sandbox, "victim.txt")
    with open(victim, "w") as handle:
        handle.write("untouched\n")
    os.symlink(victim, os.path.join(repo, ".perusal-snapshot"))
    git("add", "-f", ".perusal-snapshot")
    git("commit", "-qm", "qa: a tracked marker symlink")
    git("checkout", "-q", "corpus/trunk")
    ctx.record(5, "open the marker branch", "review", "open", ".:corpus/pr/grouping", "--base", "corpus/trunk", cwd=repo)
    ctx.record(5, "ai with a tracked marker", "ai", "ask", "Still works?", cwd=repo, expect=[r"All good"])
    with open(victim) as handle:
        ctx.check(handle.read() == "untouched\n", "something was written through the tracked symlink")

    # step 6
    ctx.cli("review", "use", ctx.url(26))
    ctx.record(6, "chat show", "ai", "chat", "show", expect=[r"Anything"])
    ctx.record(6, "chat new", "ai", "chat", "new")
    ctx.record(6, "chat is empty", "ai", "chat", "show", absent=[r"Anything"])
    ctx.record(6, "prompt show", "ai", "prompts", "show", "review")
    ctx.record(6, "prompt set", "ai", "prompts", "set", "review", "Be brief.")
    ctx.record(6, "prompt changed", "ai", "prompts", "show", "review", expect=[r"Be brief\."])
    ctx.record(6, "prompt reset", "ai", "prompts", "reset", "review")
    ctx.record(6, "prompt default again", "ai", "prompts", "show", "review", absent=[r"Be brief\."])

    # step 7: a custom agent command; the real agents need a person's account
    ctx.cli("config", "set", "agent_command", f"{fake.path} {{prompt}}")
    ctx.record(7, "custom agent command", "ai", "ask", "With my own command?", expect=[r"All good"])
    ctx.note(7, "real agents", "claude, gemini, codex and opencode call a model on a person's account: not run here")
    ctx.note(8, "branch hooks", "whether an agent runs a hook committed by the branch can only be seen with the real "
             "agents: not run here (the snapshot and flags are covered by crates/agents tests)")
