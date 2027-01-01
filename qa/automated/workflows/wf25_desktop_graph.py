"""WF-25: the commit graph, the CI icon and the banner that offers the latest commits."""

import json
import os
import secrets
import ssl
import subprocess
import urllib.parse
import urllib.request

from harness.context import workflow
from harness.corpus import git
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

FIRST, SECOND = (1290, 290), (1290, 340)  # the two newest commits of the Commits panel
HEADER_BOX = (400, 45, 700, 34)
CHECKS = (1450, 275, 30, 90)  # the ticks of the commits in scope
BANNER = (800, 96, 200, 40)  # the strip under the header that offers the latest commits
BANNER_FILL = "#292519"
MOVE_BUTTON = (1270, 95, 160, 30)
ALONE = -28  # a single file is listed without the hint about picking several
TEAL, PINK = "#2ea5a5", "#d95f9e"  # the avatars generated for two of the corpus authors


def avatar(x, y, ground, why):
    """A round picture, not a blank, is centred on `x, y` over a `ground` background."""
    return lacks((x - 8, y - 8, 16, 16), ground, why, most=150)


def scoped(rows_listed):
    """The banner of a commit scope pushes the rows down."""
    return [has((0, 236, 380, 34), SELECTED, "the scope banner", least=6000),
            *[has((14, row(i) + 7, 16, 30 - 14), colour, f"row {i + 1}'s status", least=3, tolerance=30)
              for i, colour in enumerate(rows_listed)]]


WHOLE = [*rows(2), badge(0, SUCCESS, "notify.py is new"), badge(1, SUCCESS, "so is its test"),
         lacks(CHECKS, ACCENT, "no commit is in scope"), BAR_READY]


@workflow("WF-25", forge=True)
def commit_graph_ci_and_refresh(ctx):
    """Steps 1-4 on #8, #2, #11 and #9."""
    graph(ctx)
    avatars(ctx)
    uploaded_picture(ctx)
    ci_and_link(ctx)
    refresh(ctx)


def opened(ctx, number):
    app = ctx.app(ctx.url(number))
    app.wait_for([OVERVIEW_TAB, BAR_READY], timeout=180)
    return app


def graph(ctx):
    """Step 1 on #8, and the commit that only drops a file."""
    with opened(ctx, 8) as app:
        app.key("o")
        ctx.screenshot(app, 1, "whole request", WHOLE)
        app.click(*FIRST)
        ctx.screenshot(app, 1, "one commit",
                       [has((1450, 275, 30, 34), ACCENT, "the first commit is ticked", least=1),
                        lacks((1450, 320, 30, 45), ACCENT, "only it"), *scoped([SUCCESS, SUCCESS])])
        app.click(*SECOND, modifier="shift")
        ctx.screenshot(app, 1, "a range of commits",
                       [has((1450, 320, 30, 45), ACCENT, "the second is ticked too", least=1),
                        *scoped([SUCCESS, SUCCESS, DANGER])])
        app.key("x")
        ctx.screenshot(app, 1, "x clears the range", WHOLE)
        app.click(*SECOND)
        ctx.screenshot(app, 1, "a commit that only drops a file",
                       [*scoped([DANGER]), has((430, 270, 700, 60), REMOVED, "its removed line", least=2000),
                        lacks((0, 320, 379, 500), SUCCESS, "no other file")])
        app.key("x")
        ctx.screenshot(app, 2, "commit authors",
                       [*[has((1174, y - 8, 16, 16), TEAL, f"the avatar of commit {i}", least=100)
                          for i, y in enumerate((302, 352, 402, 452), 1)],
                        has((1174, 494, 16, 16), PINK, "another author, another avatar", least=100)])


def avatars(ctx):
    with opened(ctx, 2) as app:
        authors = [avatar(479, 313, BG, "the request's author"), OVERVIEW_TAB]
        if ctx.forge.name == "gitlab":  # #2 on GitHub has no comment of its own on the overview, only on lines
            authors += [avatar(434, 577, SURFACE, "the author of a comment"),
                        avatar(434, 577, BG, "inside the comment's card")]
        ctx.screenshot(app, 2, "thread authors on the overview", authors)
        app.key("o")
        card = at(396, 500, ACCENT, "the card of a thread on a line")
        app.wait_for([card], timeout=90)  # the threads arrive after the diff
        ctx.screenshot(app, 2, "thread authors in the diff",
                       [card, avatar(463, 494, SURFACE, "the author of a thread on a line"), CODE_TAB])


PICTURE = "#ff00ff"  # a colour no theme and no generated avatar has
SIGNATURES = (b"\x89PNG", b"\xff\xd8\xff", b"GIF8", b"RIFF")


def uploaded_picture(ctx):
    """Step 2: real pictures load. On GitHub the authors' own are downloaded. On the local GitLab a throwaway user with
    an uploaded picture reviews a throwaway request, and only `PERUSAL_CA_FILE` trusts the host's private CA, as on a
    person's machine."""
    if ctx.forge.name == "github":
        folder = os.path.join(ctx.env["PERUSAL_HOME"], "avatars")
        files = os.listdir(folder) if os.path.isdir(folder) else []
        ctx.check(files, "no profile picture was downloaded")
        for name in files:
            with open(os.path.join(folder, name), "rb") as handle:
                ctx.check(handle.read(4).startswith(SIGNATURES), f"{name} is not a picture")
        return
    if not ctx.may_write() or not gitlab(ctx, "GET", "/user").get("is_admin"):
        ctx.unchecked("WF-25 step 2 (uploaded picture): making a user with one needs an administrator of the GitLab")
        return
    made = ctx.disposable(fresh=True)
    user = picture_user(ctx)
    system_trust = ctx.env.pop("SSL_CERT_FILE", None)
    try:
        project = urllib.parse.quote(ctx.forge.project, safe="")
        gitlab(ctx, "POST", f"/projects/{project}/members", {"user_id": user, "access_level": 30})
        gitlab(ctx, "PUT", f"/projects/{project}/merge_requests/{made.number}", {"reviewer_ids": [user]})
        with ctx.app(made.url) as app:
            app.wait_for([OVERVIEW_TAB, BAR_READY], timeout=180)
            ctx.screenshot(app, 2, "an uploaded picture on the overview",
                           [has((386, 280, 744, 90), PICTURE, "the reviewer's own picture", least=150), OVERVIEW_TAB])
    finally:
        if system_trust:
            ctx.env["SSL_CERT_FILE"] = system_trust
        gitlab(ctx, "DELETE", f"/users/{user}?hard_delete=true")


def picture_user(ctx):
    """A new user whose uploaded picture is one flat colour. Returns its id."""
    name = f"qa-picture-{secrets.token_hex(4)}"
    user = gitlab(ctx, "POST", "/users", {"username": name, "name": name, "email": f"{name}@qa.invalid",
                                          "password": secrets.token_urlsafe(24), "skip_confirmation": True})["id"]
    picture = os.path.join(ctx.sandbox, "avatar.png")
    subprocess.run(["convert", "-size", "80x80", f"xc:{PICTURE}", picture], check=True)
    with open(picture, "rb") as handle:
        body = (b'--qa\r\nContent-Disposition: form-data; name="avatar"; filename="qa.png"\r\n'
                b"Content-Type: image/png\r\n\r\n" + handle.read() + b"\r\n--qa--\r\n")
    gitlab(ctx, "PUT", f"/users/{user}", body, "multipart/form-data; boundary=qa")
    return user


def gitlab(ctx, method, path, data=None, content_type="application/json"):
    """One call of the GitLab API. `data` is sent as JSON unless it is already bytes."""
    base = "/".join(ctx.forge.repo_url.split("/")[:3])
    if data is not None and not isinstance(data, bytes):
        data = json.dumps(data).encode()
    request = urllib.request.Request(f"{base}/api/v4{path}", method=method, data=data,
                                     headers={"PRIVATE-TOKEN": ctx.forge.token, "Content-Type": content_type})
    context = ssl.create_default_context(cafile=os.environ.get("PERUSAL_CA_FILE"))
    with urllib.request.urlopen(request, timeout=60, context=context) as got:
        body = got.read()
    return json.loads(body) if body else None


def ci_and_link(ctx):
    """Step 3: the failed pipeline's icon, and the link to the request. The browser is a script that writes the URL."""
    with opened(ctx, 11) as app:
        failed = has(HEADER_BOX, DANGER, "the pipeline failed", least=40)
        ctx.screenshot(app, 3, "failed pipeline icon", [failed, OVERVIEW_TAB])
        app.click(*app.find(DANGER, HEADER_BOX))
        ctx.screenshot(app, 3, "the icon opens the pipeline", [failed])
        pipeline = f"{ctx.url(11)}/{'pipelines' if ctx.forge.name == 'gitlab' else 'checks'}"
        ctx.check(browser(ctx) == [pipeline], f"the icon opened {browser(ctx)}, expected {pipeline}")
        app.click(650, 62)
        ctx.screenshot(app, 3, "the link opens the request", [failed])
        ctx.check(browser(ctx) == [pipeline, ctx.url(11)], f"the link opened {browser(ctx)[1:]}")


def browser(ctx):
    """What the app has asked the browser to open."""
    try:
        with open(ctx.opened) as handle:
            return handle.read().split()
    except FileNotFoundError:
        return []


def refresh(ctx):
    """Step 4. #9 has its new commits already, so the head is moved on a throwaway request instead."""
    if not ctx.may_write():
        ctx.unchecked("WF-25 step 4 (refresh banner): needs new commits on the host; set PERUSAL_QA_GITHUB_WRITES=1")
        return
    made = ctx.disposable(fresh=True)
    slug, url = made.slug, made.url
    ctx.cli("review", "open", url)
    path = ctx.cli_json("files", "-r", url)[0]["path"]
    ctx.cli("comment", "add", "-r", url, "--path", path, "--line", "1", "Kept across the move.")
    ctx.env["PERUSAL_POLL_SECS"] = "5"
    no_banner = lacks(BANNER, BANNER_FILL, "no banner")
    with ctx.app(url) as app:
        app.wait_for([OVERVIEW_TAB, BAR_READY], timeout=180)
        ctx.screenshot(app, 4, "a request before new commits", [no_banner, *rows(1, shift=ALONE), ONE_DRAFT])
        ctx.activity("push-more", slug)
        ctx.screenshot(app, 4, "banner after new commits",
                       [has(BANNER, BANNER_FILL, "the banner", least=3000),
                        has(MOVE_BUTTON, BUTTON, "Move to latest", least=2000), *rows(1, shift=ALONE + 43)])
        app.click(1345, 110)
        ctx.screenshot(app, 4, "moved to latest", [no_banner, *rows(2), ONE_DRAFT])
        survives(ctx, url, path)
        ctx.activity("push-more", slug)
        app.wait_for([has(BANNER, BANNER_FILL, "the host has the commit", least=3000)])  # or R finds nothing yet
        app.key("r")
        ctx.screenshot(app, 4, "r takes the newer commits", [no_banner, *rows(3), ONE_DRAFT])
        survives(ctx, url, path)


def survives(ctx, url, path):
    """The draft is still on its line: the new commits did not touch it."""
    drafts = [(d["where"], d["lines"], d["stale"]) for d in ctx.cli_json("comment", "list", "-r", url)]
    ctx.check(drafts == [(f"{path}:1", "1", False)], f"the draft moved or went stale: {drafts}")
