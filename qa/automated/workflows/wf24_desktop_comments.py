"""WF-24: comments, threads, submit and AI in the desktop app."""

import os
import re
import time

from harness import ocr
from harness.context import workflow
from harness.mockhost import MockHost
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

# The composer at the bottom of the diff.
WRITE, PREVIEW, SUGGEST = (427, 690), (499, 690), (1107, 690)
PUBLISH_NOW = (933, 845)
# The draft card under line 19 of #1.
DRAFT_EDIT, DRAFT_DELETE, DRAFT_FOLD = (1061, 414), (1099, 414), (417, 414)
DRAFT_MARK = (398, 380)  # beside the line, once the card is folded
# In the Drafts panel with two drafts: the first (the answer, on line 4) and the second (the finding, on line 3).
PANEL_DISCARD_FIRST, PANEL_EDIT_SECOND = (1454, 594), (1422, 666)
# The first thread card under line 13 of #2, once it is the bot's: its header is at y 495.
CARD_Y = 495
# The selection toolbar: the part of the right panel it must reach over for a selection at the diff's right edge, and the
# Ask AI tab of that panel.
OVER_PANEL = (1150, 315, 310, 65)
ASK_AI_TAB = (1277, 221)
CHAT = (1145, 290, 330, 400)
# The raw-source button of the bot's thread, with and without a resolve button beside it.
RAW_X = {True: 993, False: 1027}
# The card of a thread of one's own under line 1: its edit and delete buttons put these at the same place on each host.
# Without a resolve button (the host refuses GraphQL), Reply moves into its place.
REPLY, RESOLVE, LIKE = (962, 314), (997, 314), (1031, 314)
# Header, quit dialog and finish dialog.
AI_REVIEW, WINDOW_CLOSE = (1323, 62), (1457, 17)
CANCEL, DISCARD, KEEP, SUBMIT = (582, 548), (690, 548), (821, 548), (949, 548)
POST_REVIEW = (933, 633)
BAR_COMMENT, OVERVIEW_BAR_COMMENT = (715, 828), (783, 828)
# What a picture shows, as spots. `DIFF_GREEN` is an added line's number column; `CHIP` the fill behind `inline code`
# and behind the buttons of the header.
DIFF_GREEN, CHIP, DRAFT_BADGE, ICON = "#194e33", "#1c2128", "#322e22", "#e6edf3"
AI_BADGE = "#2b2842"  # the fill behind "AI" in the Drafts panel
FIRST_TAG, SECOND_TAG = (1230, 585, 60, 18), (1230, 657, 60, 18)
BOT_BELOW = {"github": 710, "gitlab": 650}  # under the bot's thread: a diff line, so the card ends above it
SELECTION = [has((390, 380, 700, 18), "#163056", "line 19 is selected", least=800, tolerance=10),
             has((530, 335, 400, 40), ACCENT, "the toolbar over the selection", least=200), CODE_TAB]
ADD_DRAFT = has((1000, 830, 130, 30), BUTTON, "the composer's green button", least=1500)
PREVIEWED = [ADD_DRAFT, has((386, 620, 744, 100), ACCENT, "Preview is the composer's tab", least=100, tolerance=10),
             has((386, 650, 744, 170), AMBER, "the suggested change", least=10, tolerance=30),
             lacks((390, 700, 740, 160), "#2d1517", "nothing is removed by an unchanged suggestion", most=100,
                   tolerance=4)]
CHANGE = [has((390, 700, 740, 160), "#2d1517", "the line being replaced", least=5000, tolerance=4),
          has((390, 700, 740, 160), "#12261e", "the replacement", least=5000, tolerance=4)]
COMPOSING = [ADD_DRAFT, has((386, 620, 744, 240), ACCENT, "the text box has the keyboard", least=1500, tolerance=10)]
DRAFT_CARD = has((390, 400, 740, 140), AMBER, "the draft's card", least=400, tolerance=20)
TWO_AI_DRAFTS = [has((390, 330, 740, 200), AMBER, "two draft cards", least=2000, tolerance=20), ONE_DRAFT]
QUIT_PROMPT = [has((461, 317, 558, 266), BUTTON, "Submit in the quit prompt", least=2000),
               has((461, 317, 558, 266), AMBER, "its warning sign", least=50, tolerance=20)]
FINISH_DIALOG = [has((461, 276, 558, 384), BUTTON, "Post review", least=2000),
                 has((461, 276, 558, 384), ACCENT, "the verdict and the summary box", least=500, tolerance=10)]
# A strip of the Overview's conversation, the surface pixels that mean 1, 3 or 4 comments, and the most one comment fills.
# On GitHub the description and every comment end in a footer: the cards start lower and only two fit the strip.
CARDS = {"gitlab": ((990, 440, 70, 420), {1: 4500, 3: 13500, 4: 19000}, 12000),
         "github": ((990, 585, 70, 275), {1: 4500, 3: 13500, 4: 13500}, 12000)}


def conversation(cards, forge):
    """About `cards` comments are on the Overview, and none of them is still a draft."""
    box, least, most_for_one = CARDS[forge]
    spots = [has(box, SURFACE, f"{cards} comment(s) in the conversation", least=least[cards]), OVERVIEW_TAB,
             # right of the avatars: an orange one's edge has the badge's brown
             lacks((450, 440, 680, 400), DRAFT_BADGE, "no draft is left in the conversation", most=20)]
    if cards == 1:
        spots.append(lacks(box, SURFACE, "only one comment", most=most_for_one))
    return spots


OVERVIEW_COMMENT = {"github": (957, 560), "gitlab": (957, 491)}  # under the description, which differs


@workflow("WF-24", forge=True)
def comments_threads_submit_and_ai(ctx):
    """Steps 1-5 on #1, #2 and #26; what is posted goes to throwaway requests."""
    toolbar_stays_in_view(ctx)
    drafts(ctx)
    thread(ctx)
    ai(ctx)
    closing(ctx)
    submitting(ctx)
    submitting_in_part(ctx)


def opened(ctx, url, changes=True):
    app = ctx.app(url)
    app.wait_for([OVERVIEW_TAB, BAR_READY], timeout=180)
    if changes:
        app.key("o")
    return app


def draft_bodies(ctx, url):
    return [d["body"] for d in ctx.cli_json("comment", "list", "-r", url)]


def drafts(ctx):
    """Steps 1 and 2 on #1: nothing here reaches the host."""
    url = ctx.url(1)
    with opened(ctx, url) as app:
        toolbar_stays_visible(ctx, app)
        app.click(560, 380)  # line 19
        ctx.screenshot(app, 1, "a line is selected",
                       SELECTION)
        app.click(560, 400, modifier="shift")
        ctx.screenshot(app, 1, "a range is selected",
                       [has((390, 400, 700, 18), "#163056", "line 20 joins the selection", least=800, tolerance=10),
                        *SELECTION])
        app.click(560, 380)
        app.key("c")
        app.type("Name the limit.")
        app.click(*SUGGEST)
        app.click(*PREVIEW)
        ctx.screenshot(app, 1, "preview of a fresh suggestion",
                       PREVIEWED)
        app.click(*WRITE)
        app.key("Up", "Up", "Up", "Up", "Up", "End")  # the first line, without clicking into the text
        app.type(" Please.")
        app.click(*PREVIEW)
        ctx.screenshot(app, 1, "write keeps the keyboard",
                       PREVIEWED)
        app.click(*WRITE)
        app.key("ctrl+Return")
        ctx.screenshot(app, 1, "a draft card",
                       [DRAFT_CARD, ONE_DRAFT, lacks((390, 400, 740, 140), "#2d1517", "no line is replaced", tolerance=4)])
        ctx.check(draft_bodies(ctx, url)[0].startswith("Name the limit. Please."), f"saved: {draft_bodies(ctx, url)}")
        app.click(*DRAFT_FOLD)
        app.move(760, 700)
        ctx.screenshot(app, 1, "the card collapsed",
                       [lacks((390, 430, 740, 110), AMBER, "its body is folded away", most=0, tolerance=20), ONE_DRAFT])
        app.click(*DRAFT_MARK)
        app.move(760, 700)
        ctx.screenshot(app, 1, "and expanded again", [has((390, 430, 740, 110), AMBER, "the body is back", least=100,
                                                         tolerance=20)])
        app.click(*DRAFT_EDIT)
        app.key("Up", "End", "Left", "Left", "BackSpace")
        app.type("1")  # 3600 becomes 3601 in the suggestion
        app.click(*PREVIEW)
        ctx.screenshot(app, 1, "editing shows the change",
                       [*CHANGE, ADD_DRAFT])
        app.click(WRITE[0], WRITE[1] - 19)  # the two lines of the change make the composer taller
        app.key("ctrl+Return")
        ctx.screenshot(app, 1, "the edit is saved",
                       [DRAFT_CARD, ONE_DRAFT,
                        has((390, 400, 740, 150), "#2d1517", "the card shows the change", least=5000, tolerance=4)])
        ctx.check("3601" in draft_bodies(ctx, url)[0], f"the edit was not saved: {draft_bodies(ctx, url)}")
        app.click(*DRAFT_DELETE)
        app.move(760, 700)
        ctx.screenshot(app, 1, "the draft is deleted",
                       [lacks((390, 400, 740, 200), AMBER, "no draft card", tolerance=20),
                        lacks((1140, 50, 90, 26), ACCENT, "no draft is counted", tolerance=40), CODE_TAB])
        ctx.check(draft_bodies(ctx, url) == [], f"still there: {draft_bodies(ctx, url)}")

        app.click(*BAR_COMMENT)
        app.type("From the bar below the diff.")
        ctx.screenshot(app, 2, "a global comment from the bottom bar",
                       COMPOSING)
        app.key("ctrl+Return")
        app.key("o")
        ctx.screenshot(app, 2, "it is on the overview",
                       [OVERVIEW_TAB, ONE_DRAFT,
                        has((390, 480, 740, 300), DRAFT_BADGE, "the draft is in the conversation", least=300)])
        app.click(*OVERVIEW_COMMENT[ctx.forge.name])
        app.type("From the overview.")
        ctx.screenshot(app, 2, "a global comment from the overview",
                       [*COMPOSING, OVERVIEW_TAB])
        app.key("ctrl+Return")
        ctx.screenshot(app, 2, "two global drafts",
                       [OVERVIEW_TAB, ONE_DRAFT,
                        has((390, 700, 740, 90), DRAFT_BADGE, "a second draft in the conversation", least=200),
                        has((1400, 575, 70, 30), "#8d96a0", "the first draft in the panel", least=30, tolerance=10),
                        has((1400, 650, 70, 30), "#8d96a0", "the second draft in the panel", least=30, tolerance=10)])
        bodies = sorted(draft_bodies(ctx, url))
        ctx.check(bodies == ["From the bar below the diff.", "From the overview."], f"saved: {bodies}")


def toolbar_stays_visible(ctx, app):
    """The toolbar over a selection is wholly in the window and never under a panel or over Settings."""
    over = has(OVER_PANEL, ACCENT, "the toolbar reaches over the right panel", least=150)
    gone = lacks(OVER_PANEL, ACCENT, "no toolbar over Settings", most=60)
    app.click(1110, 380)  # the right end of line 19
    ctx.screenshot(app, 1, "the toolbar at the right edge", [over, CODE_TAB])
    app.key("s")
    ctx.screenshot(app, 1, "settings cover the toolbar", [gone])
    app.key("Escape")
    ctx.screenshot(app, 1, "the toolbar is back after settings", [over])
    app.key("Escape")  # the selection


def toolbar_stays_in_view(ctx):
    """On #26, whose one file is longer than the diff: selections at the top and bottom, and one scrolled away."""
    with opened(ctx, ctx.url(26)) as app:
        app.click(560, 282)  # the first line: no room above it
        ctx.screenshot(app, 1, "the toolbar at the top edge",
                       [has((530, 232, 460, 60), ACCENT, "the toolbar is below the header", least=200), CODE_TAB])
        app.key("Escape")
        app.click(560, 780)  # the last line above the floating bar
        ctx.screenshot(app, 1, "the toolbar at the bottom edge",
                       [has((530, 710, 460, 50), ACCENT, "the toolbar above the last line", least=200), BAR_READY])
        app.move(760, 500)
        app.xdotool("click", "--repeat", "12", "5")  # the selected line leaves the view
        app.wait_stable()
        ctx.screenshot(app, 1, "the toolbar of a line scrolled away",
                       [has((530, 232, 460, 560), ACCENT, "the toolbar is still in the diff", least=200), BAR_READY])


def chat_of(ctx, url):
    return [(m["role"], m["text"]) for m in ctx.cli_json("ai", "chat", "show", "-r", url)["messages"]]


def cli_threads(ctx, url):
    return ctx.cli_json("thread", "list", "-r", url)


def thread(ctx):
    """Step 3 on #2, whose threads other people wrote: the card, its reply and its raw source."""
    url = ctx.url(2)
    raw_x = RAW_X[ctx.forge.resolves_threads()]
    below = BOT_BELOW[ctx.forge.name]
    with opened(ctx, url) as app:
        app.wait_for([at(396, 500, ACCENT)], timeout=90)  # the threads arrive after the diff
        # Where the host tells which thread is resolved (GraphQL on GitHub) that one is folded away by itself
        if ctx.forge.name == "github" and not any(t["resolved"] for t in cli_threads(ctx, url)):
            app.click(417, CARD_Y)  # collapse the first card, so the bot's thread is the first
        ctx.screenshot(app, 3, "the bot thread and its reply",
                       [at(396, below, DIFF_GREEN, "the card ends after one reply"), at(396, 500, ACCENT, "an open thread"),
                        has((400, 520, 720, 90), CHIP, "inline code is drawn as code", least=1000, tolerance=2)])
        app.click(raw_x, CARD_Y)
        app.move(760, 250)
        ctx.screenshot(app, 3, "raw markdown",
                       [at(396, 500, ACCENT, "the same card"),
                        lacks((400, 520, 720, 90), CHIP, "the source has no code chips", most=100, tolerance=2)])
        app.click(raw_x, CARD_Y)
    replying(ctx)


def commented_request(ctx, text):
    """A throwaway request with one thread of its own on line 1 of its only file."""
    url = ctx.disposable(fresh=True).url
    ctx.cli("review", "open", url)
    path = ctx.cli_json("files", "-r", url)[0]["path"]
    ctx.cli("comment", "add", "-r", url, "--path", path, "--line", "1", ctx.posted(text))
    ctx.cli("submit", "-r", url, "--verdict", "comment", "--yes")
    return url


def edge(colour, footer):
    """The left edge of the card under line 1, below where a card with one comment ends. A footer on posted text makes
    every comment taller."""
    return (394, 455 if footer else 385, 5, 55), colour


def replying(ctx):
    """Step 3, what posts: reply, react and resolve on a thread of a throwaway request."""
    if not ctx.may_write():
        ctx.unchecked("WF-24 step 3 (reply, resolve, react) posts; set PERUSAL_QA_GITHUB_WRITES=1")
        return
    url = commented_request(ctx, "QA: should this line be named?")
    resolvable = ctx.forge.resolves_threads()
    if not resolvable:
        ctx.unchecked("WF-24 step 3 resolve and resolved state: the host refuses GraphQL to this token (403)")
    footer = bool(os.environ.get("PERUSAL_QA_COMMENT_FOOTER"))
    below, _ = edge(ACCENT, footer)
    lit = has((1016, 299, 30, 28), ICON, "the like button is lit", least=50)
    with opened(ctx, url) as app:
        app.wait_for([at(396, 300, ACCENT)], timeout=90)  # the thread arrives after the diff
        ctx.screenshot(app, 3, "a thread to answer",
                       [at(396, 300, ACCENT, "an open thread"), lacks(below, ACCENT, "one comment", most=0),
                        lacks((1016, 299, 30, 28), ICON, "not liked yet", most=10)])
        app.click(*(REPLY if resolvable else RESOLVE))
        app.type(ctx.posted("QA reply: agreed."))
        app.key("ctrl+Return")
        app.wait_stable(quiet=4, timeout=60)
        ctx.screenshot(app, 3, "replied",
                       [has(below, ACCENT, "the card grew by the reply", least=100), at(396, 300, ACCENT, "still open")])
        app.click(*LIKE)
        app.wait_stable(quiet=4, timeout=60)
        app.move(760, 700)
        ctx.screenshot(app, 3, "reacted", [lit, has(below, ACCENT, "the reply", least=100)])
        found = cli_threads(ctx, url)
        ctx.check(len(found) == 1 and len(found[0]["comments"]) == 2, f"expected one thread with a reply: {found}")
        if resolvable:
            app.click(*RESOLVE)
            app.wait_stable(quiet=4, timeout=60)
            app.move(760, 700)
            ctx.screenshot(app, 3, "resolved and folded",
                           [has((460, 271, 600, 16), "#383d1f", "the line is marked", least=5000),
                            lacks(below, ACCENT, "the card is folded away", most=0)])
            app.click(398, 280)  # the mark beside the line
            app.move(760, 700)
            ctx.screenshot(app, 3, "resolved",
                           [at(396, 300, SUCCESS, "the card is green"), has(below, SUCCESS, "down to its end", least=100)])
            ctx.check(cli_threads(ctx, url)[0]["resolved"], "the host does not have the thread resolved")


# The fake agent: a finding for a full review, a sentence for a question.
AGENT = """eval "last=\\${$#}"
case "$last" in
  *"JSON array"*) echo '[{"file":"services/ingest/search.py","start_line":3,"end_line":3,"severity":"major",'\\
'"body":"QA fake finding: build the query with parameters."}]';;
  *) echo "QA fake answer: looks safe enough.";;
esac
"""


def ai(ctx):
    """Step 4 on #26. No real agent runs: `agent_command` is a script."""
    url = ctx.url(26)
    pid = os.path.join(ctx.sandbox, "agent.pid")
    ctx.sign_in()
    ctx.set_agent(AGENT)
    with opened(ctx, url) as app:
        app.click(640, 340)  # line 4
        app.key("a")
        app.type("Is this safe?")
        app.key("Return")
        app.wait_stable(quiet=4, timeout=60)
        ctx.screenshot(app, 4, "the answer",
                       [has((1150, 340, 320, 170), "#2f2a49", "the assistant's answer", least=200),
                        has((1150, 340, 320, 170), CHIP, "in its bubble", least=4000, tolerance=2)])
        app.click(1201, 405)  # turn the answer into a draft
        ctx.screenshot(app, 4, "the answer as a draft",
                       [has((390, 350, 740, 100), AMBER, "the draft's card", least=300, tolerance=20), ONE_DRAFT])
        question = has(CHAT, ACCENT, "the question's bubble", least=1500)
        app.wait_for([question])
        ctx.check(len(chat_of(ctx, url)) == 2, f"expected the question and its answer: {chat_of(ctx, url)}")
        app.click(*AI_REVIEW)
        app.wait_stable(quiet=4, timeout=60)
        ctx.screenshot(app, 4, "findings are AI drafts",
                       TWO_AI_DRAFTS)
        ctx.check(len(draft_bodies(ctx, url)) == 2, f"expected the answer and one finding: {draft_bodies(ctx, url)}")
        app.click(*ASK_AI_TAB)
        ctx.screenshot(app, 4, "the review opened a new chat",
                       [lacks(CHAT, ACCENT, "the earlier question is not in this chat", most=100),
                        has(CHAT, CHIP, "the review's own message", least=2000, tolerance=2)])
        chat = chat_of(ctx, url)
        ctx.check(len(chat) == 1 and "AI review added" in chat[0][1], f"the review did not start its own chat: {chat}")
        ctx.set_agent(f'echo $$ > "{pid}"\nexec sleep 120\n')
        app.click(*AI_REVIEW, settle=False)
        deadline = time.monotonic() + 60
        while not os.path.exists(pid) and time.monotonic() < deadline:
            time.sleep(0.5)
        ctx.screenshot(app, 4, "reviewing with a stop button",
                       [has((1150, 285, 320, 140), "#182332", "the activity of the running review", least=20000)])
        app.click(*AI_REVIEW)  # the same button is Stop while it runs
        ctx.screenshot(app, 4, "stopped",
                       [lacks((1150, 285, 320, 140), "#182332", "nothing is running", most=100),
                        has((1085, 800, 380, 56), ACCENT, "the notice that it stopped", least=500), ONE_DRAFT])
        with open(pid) as handle:
            agent = int(handle.read())
        ctx.check(not running(agent), "the agent is still running after Stop")
        ctx.check(len(draft_bodies(ctx, url)) == 2, "a stopped review must add nothing")
    ctx.set_agent(AGENT)


def running(pid):
    try:
        with open(f"/proc/{pid}/stat") as handle:
            return handle.read().rsplit(")", 1)[1].split()[0] != "Z"
    except FileNotFoundError:
        return False


def closing(ctx):
    """Step 5: reopen with drafts, then the quit prompt's Cancel, Keep for later and Discard."""
    url = ctx.url(26)
    app = opened(ctx, url)
    ctx.screenshot(app, 5, "drafts are there after reopening",
                       TWO_AI_DRAFTS)
    app.click(*WINDOW_CLOSE)
    ctx.screenshot(app, 5, "quit with drafts",
                       QUIT_PROMPT)
    app.click(*CANCEL)
    ctx.screenshot(app, 5, "cancel stays",
                       [*TWO_AI_DRAFTS, lacks((461, 317, 558, 266), BUTTON, "the prompt is gone", most=100)])
    app.click(*WINDOW_CLOSE)
    app.wait_for(QUIT_PROMPT)  # a slow machine shows it late, and the click is lost
    app.click(*KEEP, settle=False)
    app.wait_exit()
    ctx.check(len(draft_bodies(ctx, url)) == 2, "Keep for later lost a draft")
    app = opened(ctx, url)
    ctx.screenshot(app, 5, "kept for later",
                       TWO_AI_DRAFTS)
    triage(ctx, app, url)
    app.click(*WINDOW_CLOSE)
    app.wait_for(QUIT_PROMPT)  # a slow machine shows it late, and the click is lost
    app.click(*DISCARD, settle=False)
    app.wait_exit()
    ctx.cli("comment", "list", "-r", url, expect_exit=3)  # the review and its drafts are gone
    app = opened(ctx, url)
    ctx.screenshot(app, 5, "discarded",
                       [lacks((390, 330, 740, 200), AMBER, "no draft card", most=20, tolerance=20),
                        lacks((1140, 50, 90, 26), ACCENT, "no draft is counted", tolerance=40), BAR_READY])
    app.close()


def triage(ctx, app, url):
    """Step 4: the finding is edited, the other AI draft discarded; what is left is accepted as a draft."""
    badges = [has(tag, AI_BADGE, "a draft tagged AI", least=150, tolerance=3) for tag in (FIRST_TAG, SECOND_TAG)]
    ctx.screenshot(app, 4, "two drafts to triage", badges)
    app.click(*PANEL_EDIT_SECOND)
    ctx.screenshot(app, 4, "editing a finding", [ADD_DRAFT])
    app.type(" Edited.")
    app.key("ctrl+Return")
    ctx.screenshot(app, 4, "edited", badges)
    app.click(*PANEL_DISCARD_FIRST)
    app.move(760, 700)
    ctx.screenshot(app, 4, "discarded one",
                   [has(FIRST_TAG, AI_BADGE, "the edited finding is still tagged AI", least=150, tolerance=3),
                    lacks(SECOND_TAG, AI_BADGE, "one draft is left", most=0, tolerance=3)])
    left = ctx.cli_json("comment", "list", "-r", url)
    ctx.check(len(left) == 1 and left[0]["ai"] and "parameters. Edited." in left[0]["body"],
              f"expected the edited finding alone: {left}")


def submitting(ctx):
    """Step 5, what posts: Publish now, Finish review and Submit from the quit prompt, on a throwaway request."""
    if not ctx.may_write():
        ctx.unchecked("WF-24 step 5 (publish, finish review, submit) posts; set PERUSAL_QA_GITHUB_WRITES=1")
        return
    made = ctx.disposable(fresh=True)
    slug, url = made.slug, made.url
    app = opened(ctx, url, changes=False)
    app.click(*OVERVIEW_BAR_COMMENT)
    app.type(ctx.posted("QA: published at once."))
    app.click(*PUBLISH_NOW)
    app.wait_stable(quiet=4, timeout=60)
    ctx.screenshot(app, 5, "published at once",
                   conversation(1, ctx.forge.name))
    app.click(*OVERVIEW_BAR_COMMENT)
    app.type(ctx.posted("QA: a draft for the review."))
    app.key("ctrl+Return")
    app.key("f")
    app.type(ctx.posted("QA: the summary of the review."))
    ctx.screenshot(app, 5, "finish review",
                   FINISH_DIALOG)
    app.click(*POST_REVIEW)
    app.wait_stable(quiet=5, timeout=90)
    ctx.screenshot(app, 5, "posted",
                   conversation(3, ctx.forge.name))
    ctx.check(draft_bodies(ctx, url) == [], "the drafts are still local after the review was posted")
    app.click(*OVERVIEW_BAR_COMMENT)
    app.type(ctx.posted("QA: submitted while quitting."))
    app.key("ctrl+Return")
    app.click(*WINDOW_CLOSE)
    app.wait_for(QUIT_PROMPT)  # a slow machine shows it late, and the click is lost
    app.click(*SUBMIT)  # opens Finish review; the app stays open until it is posted
    ctx.screenshot(app, 5, "submit from the quit prompt",
                   FINISH_DIALOG)
    app.click(*POST_REVIEW)
    app.wait_stable(quiet=5, timeout=90)
    ctx.screenshot(app, 5, "submitted",
                   conversation(4, ctx.forge.name))
    ctx.check(draft_bodies(ctx, url) == [], "the draft is still local after Submit")
    posted = [c["body"] for t in cli_threads(ctx, url) for c in t["comments"]]
    for text in ("published at once", "a draft for the review", "submitted while quitting"):
        found = sum(text in body for body in posted)
        ctx.check(found == 1, f"{text!r} is on the host {found} times, expected once")
    app.close()


def submitting_in_part(ctx):
    """Step 5: a host that takes only part of a review says so, and only what it did not take stays a draft. GitHub's
    submit is one call that cannot take part, so this is GitLab's."""
    if ctx.forge.name != "gitlab" or not ctx.may_write():
        return
    made = ctx.disposable(fresh=True)
    url = made.url
    ctx.cli("review", "open", url, timeout=300)
    path = ctx.cli_json("files", "-r", url)[0]["path"]
    ctx.cli("comment", "add", "-r", url, "--path", path, "--line", "1", ctx.posted("QA: taken."))
    ctx.cli("comment", "add", "-r", url, ctx.posted("QA: kept back."))

    def only_the_first(_path):
        first = made._call("GET", f"/merge_requests/{made.number}/draft_notes")[0]["id"]
        made._call("PUT", f"/merge_requests/{made.number}/draft_notes/{first}/publish")
        return 204

    part = ("POST", r"/draft_notes/bulk_publish$", only_the_first, {}, None)
    with MockHost(ctx.forge.api, [part]) as mock:
        ctx.env["PERUSAL_API_BASE"] = mock.url
        try:
            app = opened(ctx, url, changes=False)
            app.key("f")
            app.click(*POST_REVIEW)
            app.wait_stable(quiet=5, timeout=90)
            ctx.screenshot(app, 5, "only part was posted",
                           [has((0, 40, 1480, 850), DANGER, "a warning", least=40, tolerance=30)])
            shown = ocr.read(app, (0, 40, 1480, 850), ctx.sandbox)
            ctx.check(re.search(r"(?i)only|some|part", shown), f"the app does not say that part was posted: {shown}")
            app.close()
        finally:
            del ctx.env["PERUSAL_API_BASE"]
    left = draft_bodies(ctx, url)
    ctx.check(len(left) == 1 and "kept back" in left[0], f"after a partial submit these drafts are left: {left}")
