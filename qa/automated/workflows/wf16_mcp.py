"""WF-16: the MCP server's read, draft, post and AI tools, driven by `harness/mcp_client.py`. Everything that posts goes
to a disposable request."""

import json
import os
import sys
import time

from harness.context import workflow

from .wf15_ai import Fake

HARNESS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")


def tool(name, **arguments):
    return {"method": "tools/call", "params": {"name": name, "arguments": arguments}}


@workflow("WF-16", forge=True)
def mcp_server(ctx):
    """Steps 1 to 4; a model driving a review by itself needs a real agent."""

    def session(step, label, steps, flags=(), elicit=False, env=None, **kwargs):
        script = ctx.path(f"mcp-{step}-{len(os.listdir(ctx.path()))}.json")
        with open(script, "w") as handle:
            json.dump({"elicit": elicit, "steps": steps}, handle)
        argv = [sys.executable, "-B", "-m", "harness.mcp_client", script, "--", "perusal-cli", "mcp", *flags]
        kwargs.setdefault("timeout", 300)
        return ctx.terminal(step, label, argv, env=dict(env or {}, PYTHONPATH=HARNESS),
                            display=f"mcp-client <<< (perusal-cli mcp {' '.join(flags)})".replace("mcp )", "mcp)"),
                            **kwargs)

    # step 1
    ctx.record(1, "tools", "mcp", "tools", expect=[r"review_open", r"comment_add"], absent=[r"thread_reply"])
    ctx.record(1, "all tools", "mcp", "tools", "--allow-post", "--allow-ai", expect=[r"thread_reply", r"ai_ask"])
    ctx.record(1, "install", "mcp", "install", "--client", "claude-code", expect=[r"perusal"])
    session(1, "what the client lists", [{"method": "tools/list"}, {"method": "resources/list"},
                                         {"method": "prompts/list"}], ["--allow-post", "--allow-ai"],
            expect=[r"thread_reply", r"perusal://skill", r"review_pull_request"])

    # step 2: a local review and a request
    repo = ctx.corpus_clone()
    session(2, "local review", [
        tool("review_open", target=".:corpus/pr/grouping", base="corpus/trunk"), tool("files_summary"),
        tool("files_list", limit=5), tool("diff", max_lines=20),
        tool("comment_add", body="From the MCP client (qa)."), tool("comment_list"),
        tool("submit_dry_run", summary="qa"),
    ], ["-C", repo], expect=[r"From the MCP client", r"isError|submit_dry_run"], absent=[r"< error", r"isError \{"])
    # a submit preview needs a token that may submit; this session is not allowed to post (no --allow-post)
    preview = {"PERUSAL_TOKEN": ctx.forge.submit_token} if ctx.forge.read_only and ctx.forge.submit_token else None
    session(2, "pull request review", [
        tool("review_open", target=ctx.url(2)), tool("files_summary"),
        dict(tool("files_list"), save=ctx.path("mcp-files.json")),
        dict(tool("files_list", filter="bogus >"), save=ctx.path("mcp-error.json")), tool("diff", max_lines=20),
        tool("comment_add", body="A general note from MCP (qa)."), tool("submit_dry_run", summary="qa"),
        {"method": "resources/read", "params": {"uri": "perusal://review/current"}},
    ], env=preview, expect=[r"rates\.py"], absent=[r"< error"])
    with open(ctx.path("mcp-files.json")) as handle:
        over_mcp = json.load(handle)["data"]
    cli = ctx.cli_json("files", "--review", ctx.url(2))
    ctx.check(over_mcp and over_mcp == cli, f"MCP and `files --json` differ: {over_mcp} / {cli}")
    with open(ctx.path("mcp-error.json")) as handle:
        over_mcp = json.load(handle)["error"]
    cli = json.loads(ctx.cli("files", "--review", ctx.url(2), "--filter", "bogus >", "--json", expect_exit=2))["error"]
    ctx.check((over_mcp["code"], over_mcp["exit"]) == (cli["code"], cli["exit"]), f"{over_mcp} / {cli}")

    # step 3: posting is opt-in twice
    made = ctx.disposable()
    mark = f"qa {int(time.time())}"
    ctx.record(3, "open disposable", "review", "open", made.url, timeout=300)
    ctx.record(3, "draft", "comment", "add", f"Sent over MCP ({mark}).")
    summary = f"MCP summary {mark}"
    session(3, "post tool without the flag", [tool("submit", summary=summary, confirm=True)],
            expect=[r"needs_allow_post"])
    session(3, "without confirm", [tool("submit", summary=summary)], ["--allow-post"],
            expect=[r"needs_confirmation", re_escape(mark)])
    session(3, "declined", [dict(tool("submit", summary=summary, confirm=True), answer="decline")], ["--allow-post"],
            elicit=True, expect=[r"asks:", r"confirmation_declined"])
    change = ["perusal-cli", "comment", "add", "-r", made.url, f"Added while you decide ({mark})."]
    session(3, "changed while deciding", [dict(tool("submit", summary=summary, confirm=True), answer="accept",
                                               before_answer=change)], ["--allow-post"], elicit=True,
            expect=[r"needs_confirmation"])
    ctx.record(3, "nothing posted yet", "thread", "list", "--state", "all", absent=[re_escape(mark)])
    session(3, "accepted", [dict(tool("submit", summary=summary, confirm=True), answer="accept")], ["--allow-post"],
            elicit=True, expect=[r"asks:"], absent=[r"isError \{"])
    ctx.record(3, "posted", "thread", "list", "--state", "all", expect=[re_escape(mark)])

    # step 4: AI tools, with the stand-in agent
    fake = Fake(os.path.join(ctx.sandbox, "fake"))
    fake.say("answer", "Nothing risky here.")
    for key, value in (("agent", "codex"), ("agent_path", fake.path)):
        ctx.cli("config", "set", key, value)
    session(4, "ai tool without the flag", [tool("ai_ask", question="Safe?")], expect=[r"needs_allow_ai"])
    session(4, "ai ask", [tool("review_open", target=ctx.url(2)), tool("ai_ask", question="Safe?")], ["--allow-ai"],
            expect=[r"Nothing risky here"])
    ctx.note(4, "a model drives a review", "needs a real agent on a person's account: not run here")


def re_escape(text):
    return text.replace(" ", r"\s")
