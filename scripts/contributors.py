#!/usr/bin/env python3
"""Renders the README contributor wall as an SVG, from the repository's GitHub contributors.

Used by .github/workflows/contributors.yml. Excludes AI coding agents' accounts (`claude`,
`codex`, `copilot`, `cursor`, `devin`, `gemini`, which appear through `Co-Authored-By` trailers
or agent commits) and bot accounts. Avatars are embedded in the SVG, because an image shown in
a README cannot load other images.

    contributors.py --repo OWNER/NAME --out contributors.svg      # GitHub API (GH_TOKEN)
    contributors.py --input contributors.json --out x.svg --no-avatars   # offline rendering
"""
import argparse
import base64
import html
import json
import os
import urllib.request

# AI coding agents (compared in lower case); `*[bot]` accounts are excluded separately.
EXCLUDED = {"claude", "codex", "copilot", "cursor", "cursoragent", "devin", "gemini"}
PER_ROW = 12
CELL = 72  # avatar 56 px + margin
SIZE = 56


def api(url: str) -> list:
    req = urllib.request.Request(url, headers={"Accept": "application/vnd.github+json", "User-Agent": "steno-contributors"})
    token = os.environ.get("GH_TOKEN")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)


def fetch_contributors(repo: str) -> list:
    out, page = [], 1
    while True:
        batch = api(f"https://api.github.com/repos/{repo}/contributors?per_page=100&page={page}")
        out += batch
        if len(batch) < 100:
            return out
        page += 1


def keep(c: dict) -> bool:
    login = c.get("login") or ""
    return bool(login) and c.get("type") == "User" and login.lower() not in EXCLUDED and not login.endswith("[bot]")


def avatar_data(url: str) -> str:
    sep = "&" if "?" in url else "?"
    with urllib.request.urlopen(f"{url}{sep}s={SIZE * 2}", timeout=30) as r:
        mime = r.headers.get_content_type() or "image/png"
        return f"data:{mime};base64,{base64.b64encode(r.read()).decode()}"


def render(people: list, avatars: bool) -> str:
    rows = max(1, (len(people) + PER_ROW - 1) // PER_ROW)
    width = min(len(people), PER_ROW) * CELL or CELL
    height = rows * CELL
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">',
        f'<defs><clipPath id="c"><circle cx="{SIZE // 2}" cy="{SIZE // 2}" r="{SIZE // 2}"/></clipPath></defs>',
    ]
    for i, c in enumerate(people):
        x, y = (i % PER_ROW) * CELL + (CELL - SIZE) // 2, (i // PER_ROW) * CELL + (CELL - SIZE) // 2
        login = html.escape(c["login"])
        parts.append(f'<g transform="translate({x},{y})"><title>{login}</title>')
        if avatars:
            parts.append(f'<image width="{SIZE}" height="{SIZE}" clip-path="url(#c)" href="{avatar_data(c["avatar_url"])}"/>')
        else:
            parts.append(f'<circle cx="{SIZE // 2}" cy="{SIZE // 2}" r="{SIZE // 2}" fill="#8790ff"/>')
            parts.append(f'<text x="{SIZE // 2}" y="{SIZE // 2 + 7}" text-anchor="middle" font-family="sans-serif" font-size="20" fill="#fff">{login[:1].upper()}</text>')
        parts.append("</g>")
    parts.append("</svg>")
    return "\n".join(parts) + "\n"


def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("--repo", default="NakileSolutions/Steno")
    p.add_argument("--input", help="contributors JSON (GitHub API shape) instead of calling the API")
    p.add_argument("--out", required=True)
    p.add_argument("--no-avatars", action="store_true", help="initials instead of avatars (offline)")
    a = p.parse_args()
    raw = json.load(open(a.input)) if a.input else fetch_contributors(a.repo)
    people = [c for c in raw if keep(c)]
    with open(a.out, "w") as f:
        f.write(render(people, not a.no_avatars))
    print(f"{len(people)} contributors: {', '.join(c['login'] for c in people)}")


if __name__ == "__main__":
    main()
