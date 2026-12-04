"""Makes the pages that are published beside the user guide from the repository's Markdown files:
site/privacy.html from PRIVACY.md, site/license.html from LICENSE.md and
site/keyboard.html from docs/KEYBOARD.md.

The Markdown file stays the only copy of the text. Each page borrows the style sheet of site/index.html so
they look alike. Run by .github/workflows/pages.yml; to try it locally:

    pip install markdown
    python .github/scripts/make-site-pages.py

The results are not kept in git. To publish another file, add it to PAGES.
"""
import html
import pathlib
import re

import markdown

# (Markdown file, page to make in site/, what the page says it is about)
PAGES = [
    ("PRIVACY.md", "privacy.html", "What the VT520 Emulator does and does not do with your information."),
    ("LICENSE.md", "license.html", "The license the VT520 Emulator is released under."),
    ("docs/KEYBOARD.md", "keyboard.html", "Notes on how the VT520 Emulator's keyboard works and what limits it."),
]

root = pathlib.Path(__file__).resolve().parents[2]
guide = (root / "site" / "index.html").read_text(encoding="utf-8")
style = re.search(r"<style>.*?</style>", guide, re.S).group(0)

for source, target, about in PAGES:
    text = (root / source).read_text(encoding="utf-8")
    title = re.match(r"#\s+(.+)", text).group(1).strip()
    body = markdown.markdown(re.sub(r"^#\s+.+\n", "", text, count=1), extensions=["sane_lists", "tables", "fenced_code"])
    page = f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>VT520 Emulator: {html.escape(title)}</title>
<meta name="description" content="{html.escape(about)}">
<link rel="icon" type="image/png" href="images/icon.png">
{style}
</head>
<body>
<main>

<header>
  <img src="images/icon.png" alt="">
  <div>
    <h1>{html.escape(title)}</h1>
    <p>VT520 Emulator</p>
  </div>
</header>

{body}

<footer>
  <p><a href="./">Back to the user guide</a></p>
</footer>

</main>
</body>
</html>
"""
    (root / "site" / target).write_text(page, encoding="utf-8")
    print(f"wrote site/{target}")
