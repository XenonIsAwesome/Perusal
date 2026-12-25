"""Where the corpus requests live: GitHub, or a self-hosted GitLab (the Docker stack of perusal-corpus).

Everything is read from the environment, so a token never lands on a command line or in a file of this repository.

GitHub:  PERUSAL_QA_GITHUB_TOKEN (else GH_TOKEN, GITHUB_TOKEN), PERUSAL_QA_GITHUB_REPO, PERUSAL_QA_GITHUB_URL
GitLab:  GITLAB_URL, GITLAB_TOKEN, GITLAB_PROJECT, PERUSAL_CA_FILE: what `scripts/gitlab_stack.py run` sets
"""

import json
import os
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

    def request_url(self, request):
        """The URL of corpus request `#request` (catalogue numbering, which is GitHub's)."""
        if self.name == "github":
            return f"{self.repo_url}/pull/{request}"
        number = (self.numbers or {}).get(request, request)
        return f"{self.repo_url}/-/merge_requests/{number}"

    @property
    def secrets(self):
        return [self.token] if self.token else []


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
        return Forge("github", f"{base}/{repo}", token)
    if name == "gitlab":
        missing = [k for k in ("GITLAB_URL", "GITLAB_TOKEN", "GITLAB_PROJECT") if not env.get(k)]
        if missing:
            raise ForgeUnavailable(f"{', '.join(missing)} not set; {STACK_HINT}")
        url = f"{env['GITLAB_URL'].rstrip('/')}/{env['GITLAB_PROJECT']}"
        if not url.startswith("https://"):
            raise ForgeUnavailable(f"Perusal only speaks HTTPS, GITLAB_URL is {env['GITLAB_URL']}")
        return Forge("gitlab", url, env["GITLAB_TOKEN"], gitlab_numbers(corpus_dir) if corpus_dir else {})
    raise ValueError(f"unknown forge '{name}' (use {' or '.join(NAMES)})")
