"""Where the corpus requests live: GitHub, or a self-hosted GitLab (the Docker stack of perusal-corpus).

Everything is read from the environment, so a token never lands on a command line or in a file of this repository.

GitHub:  PERUSAL_QA_GITHUB_TOKEN (else GH_TOKEN, GITHUB_TOKEN), PERUSAL_QA_GITHUB_REPO, PERUSAL_QA_GITHUB_URL,
         PERUSAL_QA_GITHUB_READONLY=1 (never post: a workflow stops where it would, see `Context.disposable`)
GitLab:  GITLAB_URL, GITLAB_TOKEN, GITLAB_PROJECT, PERUSAL_CA_FILE: what `scripts/gitlab_stack.py run` sets;
         PERUSAL_QA_GITLAB_READONLY=1 (never post, for gitlab.com with a `read_api` token)
"""

import json
import os
import subprocess
import urllib.error
import urllib.request
from dataclasses import dataclass

NAMES = ("github", "gitlab")
STACK_HINT = (
    "start the local GitLab from a perusal-corpus checkout that has scripts/gitlab_stack.py (PER-77): "
    "`python3 scripts/gitlab_stack.py up`, then `python3 scripts/gitlab_stack.py run python3 <perusal>/qa/automated/run.py "
    "run --forge gitlab ...`"
)


class ForgeUnavailable(Exception):
    """The selected forge is not configured, so workflows that need it are skipped."""


@dataclass
class Forge:
    name: str
    repo_url: str
    token: str = ""
    numbers: dict = None  # corpus request number -> number on this host
    read_only: bool = False  # nothing may be posted on this host
    submit_token: str = None  # read-only gitlab.com: one with `api` scope, for sign-in and submit previews alone

    def request_url(self, request):
        """The URL of corpus request `#request` (catalogue numbering, which is GitHub's)."""
        if self.name == "github":
            return f"{self.repo_url}/pull/{request}"
        number = (self.numbers or {}).get(request, request)
        return f"{self.repo_url}/-/merge_requests/{number}"

    def repo_listing_refused(self):
        """Whether the host refuses the list of your repositories, which My reviews starts from, to this token (some
        proxies allow a token only the repositories they were set up with)."""
        if self.name != "github" or not self.repo_url.startswith("https://github.com/"):
            return False
        request = urllib.request.Request("https://api.github.com/user/repos?per_page=1",
                                         headers={"Authorization": f"Bearer {self.token}",
                                                  "User-Agent": "perusal-qa"})
        try:
            with urllib.request.urlopen(request, timeout=30):
                return False
        except urllib.error.HTTPError as error:
            return error.code == 403
        except urllib.error.URLError:
            return False

    @property
    def host(self):
        """`github.com`, or `localhost:8929`."""
        return self.repo_url.split("/")[2]

    @property
    def project(self):
        """`owner/repo`, or `group/name`."""
        return self.repo_url.split("/", 3)[3]

    @property
    def api(self):
        """The REST base the providers call."""
        if self.name == "github":
            return "https://api.github.com" if self.host == "github.com" else f"https://{self.host}/api/v3"
        return f"https://{self.host}/api/v4"

    def number(self, request):
        return request if self.name == "github" else (self.numbers or {}).get(request, request)

    def short_form(self, request):
        """`github.com/o/r#12`, `localhost:8929/g/p!9`."""
        return f"{self.host}/{self.project}{'#' if self.name == 'github' else '!'}{self.number(request)}"

    def resolves_threads(self):
        """Whether a thread's resolved state can be read and changed. GitHub does both through GraphQL only, which some
        proxies refuse."""
        if self.name != "github":
            return True
        done = subprocess.run(["gh", "api", "graphql", "-f", "query={viewer{login}}"], capture_output=True,
                              env=dict(os.environ, GH_TOKEN=self.token))
        return done.returncode == 0

    @property
    def secrets(self):
        viewed = os.environ.get("PERUSAL_QA_GITHUB_VIEWED_TOKEN") if self.name == "github" else None
        return [t for t in (self.token, viewed, self.submit_token) if t]


def gitlab_numbers(corpus_dir):
    """GitHub number -> GitLab number, matched by scenario name. A freshly seeded project numbers them alike, so a
    missing file means the identity."""
    try:
        with open(os.path.join(corpus_dir, "pulls.json")) as handle:
            github = json.load(handle)["pulls"]
        with open(os.path.join(corpus_dir, "pulls.gitlab.json")) as handle:
            gitlab = json.load(handle)["pulls"]
    except (OSError, ValueError, KeyError, TypeError):
        return {}
    return {number: gitlab[slug] for slug, number in github.items() if slug in gitlab}


def select(name, env=None, corpus_dir=None):
    env = os.environ if env is None else env
    if name == "github":
        token = next((env[k] for k in ("PERUSAL_QA_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN") if env.get(k)), "")
        if not token:
            raise ForgeUnavailable("no GitHub token: set PERUSAL_QA_GITHUB_TOKEN (or GH_TOKEN)")
        base = env.get("PERUSAL_QA_GITHUB_URL", "https://github.com").rstrip("/")
        repo = env.get("PERUSAL_QA_GITHUB_REPO", "XenonIsAwesome/perusal-corpus")
        return Forge("github", f"{base}/{repo}", token, read_only=env.get("PERUSAL_QA_GITHUB_READONLY") == "1")
    if name == "gitlab":
        missing = [k for k in ("GITLAB_URL", "GITLAB_TOKEN", "GITLAB_PROJECT") if not env.get(k)]
        if missing:
            raise ForgeUnavailable(f"{', '.join(missing)} not set; {STACK_HINT}")
        url = f"{env['GITLAB_URL'].rstrip('/')}/{env['GITLAB_PROJECT']}"
        if not url.startswith("https://"):
            raise ForgeUnavailable(f"Perusal only speaks HTTPS, GITLAB_URL is {env['GITLAB_URL']}")
        return Forge("gitlab", url, env["GITLAB_TOKEN"], gitlab_numbers(corpus_dir) if corpus_dir else {},
                     read_only=env.get("PERUSAL_QA_GITLAB_READONLY") == "1",
                     submit_token=env.get("PERUSAL_QA_GITLAB_COM_SUBMIT_TOKEN") or None)
    raise ValueError(f"unknown forge '{name}' (use {' or '.join(NAMES)})")
