"""The wiki as in-app help: list its pages, read one, or search every page for words.

The pages are the Markdown files in docs/wiki of a source checkout. An install without that folder has no pages."""
from __future__ import annotations

import re
from pathlib import Path

WIKI = Path(__file__).resolve().parents[2] / "docs" / "wiki"


def pages(wiki: Path = WIKI) -> list[str]:
    return sorted(p.stem for p in wiki.glob("*.md")) if wiki.is_dir() else []


def read(page: str, wiki: Path = WIKI) -> str:
    if page not in pages(wiki):
        raise ValueError(f"no help page {page!r}; pages: {', '.join(pages(wiki)) or 'none (docs/wiki is missing)'}")
    return (wiki / f"{page}.md").read_text(encoding="utf-8")


def search(query: str, limit: int = 8, wiki: Path = WIKI) -> list[dict]:
    """Sections whose text holds every word of the query, best first: {page, heading, text}.
    When no section holds every word, sections holding any of them are returned, most words first."""
    words = [w for w in re.findall(r"\w+", query.lower()) if len(w) > 1]
    if not words:
        raise ValueError("search needs at least one word")
    found = []
    for page in pages(wiki):
        heading, lines = page, []
        for line in [*read(page, wiki).splitlines(), "# "]:
            if line.startswith("#"):
                body = "\n".join(lines).strip()
                low = (heading + "\n" + body).lower()
                hits = sum(w in low for w in words)
                if body and hits:
                    found.append((-hits, -sum(low.count(w) for w in words) - 5 * sum(w in heading.lower() for w in words),
                                  {"page": page, "heading": heading, "text": body[:1200]}))
                heading, lines = line.lstrip("# ").strip() or page, []
            else:
                lines.append(line)
    if any(-hits == len(words) for hits, _, _ in found):
        found = [f for f in found if -f[0] == len(words)]
    return [entry for _, _, entry in sorted(found, key=lambda f: f[:2])[:max(1, min(int(limit), 20))]]
