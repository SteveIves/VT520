"""Draws the application icon: a beige terminal bezel with a green prompt on a dark screen.

Writes crates/vt520/assets/icon.png (the window icon, 256x256) and icon.ico (embedded in the
Windows executable, 16 to 256 pixels). Run it from anywhere:

    python tools/icon/make_icon.py

Needs Pillow. The drawing is made at four times the size and scaled down, so the edges are smooth.
"""

from pathlib import Path

from PIL import Image, ImageDraw

BEZEL = (216, 210, 192, 255)
BEZEL_EDGE = (150, 144, 128, 255)
SCREEN = (11, 20, 16, 255)
PHOSPHOR = (61, 240, 122, 255)

SIZE = 1024


def draw() -> Image.Image:
    img = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # The case.
    d.rounded_rectangle((40, 40, 984, 984), radius=200, fill=BEZEL, outline=BEZEL_EDGE, width=16)
    # The glass.
    d.rounded_rectangle((150, 170, 874, 800), radius=120, fill=SCREEN, outline=BEZEL_EDGE, width=10)
    # A ">" prompt with round ends, and a block cursor.
    width = 96
    pts = [(310, 330), (500, 485), (310, 640)]
    d.line(pts, fill=PHOSPHOR, width=width, joint="curve")
    for x, y in (pts[0], pts[2]):
        d.ellipse((x - width / 2, y - width / 2, x + width / 2, y + width / 2), fill=PHOSPHOR)
    d.rounded_rectangle((590, 560, 770, 650), radius=18, fill=PHOSPHOR)
    # The case below the glass: a small vent slot.
    d.rounded_rectangle((380, 870, 644, 900), radius=15, fill=BEZEL_EDGE)
    return img


def main() -> None:
    assets = Path(__file__).resolve().parents[2] / "crates" / "vt520" / "assets"
    assets.mkdir(parents=True, exist_ok=True)
    big = draw()
    big.resize((256, 256), Image.LANCZOS).save(assets / "icon.png")
    big.resize((256, 256), Image.LANCZOS).save(
        assets / "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
    )
    print("wrote", assets / "icon.png", "and", assets / "icon.ico")


if __name__ == "__main__":
    main()
