"""Reads `qa/catalogue.md` (format: `qa/README.md`; checked by `cargo test -p perusal-cli --test qa_catalogue`)."""

import re
from dataclasses import dataclass

TYPES = ("terminal", "gui", "hybrid")


@dataclass(frozen=True)
class Workflow:
    id: str  # "WF-03"
    title: str
    type: str
    corpus: tuple  # request numbers
    steps: int  # how many numbered steps it has

    @property
    def folder(self):
        slug = re.sub(r"[^a-z0-9]+", "-", self.title.lower()).strip("-")
        return f"{self.id}-{slug}"[:60].rstrip("-")


def parse(text):
    """`{"WF-01": Workflow, ...}` in catalogue order."""
    found = {}
    for block in re.split(r"^## (?=WF-\d+:)", text, flags=re.M)[1:]:
        heading, _, body = block.partition("\n")
        ident, _, title = heading.partition(":")
        fields = dict(re.findall(r"^- (Type|Corpus): (.*)$", body, flags=re.M))
        kind = fields.get("Type", "").strip()
        if kind not in TYPES:
            raise ValueError(f"{ident}: type '{kind}' is not one of {', '.join(TYPES)}")
        steps = body.partition("\n### Steps\n")[2].partition("\n### Expected\n")[0]
        found[ident] = Workflow(
            id=ident,
            title=title.strip(),
            type=kind,
            corpus=tuple(int(n) for n in re.findall(r"#(\d+)", fields.get("Corpus", ""))),
            steps=len(re.findall(r"^\d+\. ", steps, flags=re.M)),
        )
    return found
