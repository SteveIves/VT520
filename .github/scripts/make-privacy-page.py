"""Makes site/privacy.html from PRIVACY.md, so the privacy policy is published with the user guide.

PRIVACY.md stays the only copy of the text. The page borrows the style sheet and the footer of
site/index.html so the two look alike. Run by .github/workflows/pages.yml; to try it locally:

    pip install markdown
    python .github/scripts/make-privacy-page.py

The result, site/privacy.html, is not kept in git.
"""
import html
import pathlib
import re

import markdown

root = pathlib.Path(__file__).resolve().parents[2]
guide = (root / "site" / "index.html").read_text(encoding="utf-8")
style = re.search(r"<style>.*?</style>", guide, re.S).group(0)
text = (root / "PRIVACY.md").read_text(encoding="utf-8")
title = re.match(r"#\s+(.+)", text).group(1).strip()
body = markdown.markdown(re.sub(r"^#\s+.+\n", "", text, count=1), extensions=["sane_lists"])

page = f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>VT520 Emulator: {html.escape(title)}</title>
<meta name="description" content="What the VT520 Emulator does and does not do with your information.">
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
(root / "site" / "privacy.html").write_text(page, encoding="utf-8")
print("wrote site/privacy.html")
