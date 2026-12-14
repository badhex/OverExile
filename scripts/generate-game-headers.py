#!/usr/bin/env python3
"""Build the embedded ink measurements from the clients' extracted Art/2DArt/Fonts.

Usage: python3 scripts/generate-game-headers.py POE1_FONT_DIRECTORY POE2_FONT_DIRECTORY
Requires Pillow with FreeType and RAQM (for Thai shaping). No font file is redistributed.
The labels in assets/game-headers/titles.tsv come from ClientStrings.datc64, specifically
PassiveTreePanelTitle, PassiveTreeRefundMode, InventoryPanelTitle, CharacterPanelTitle
(PoE1), SkillGemPanelTitle and SkillCraftingWindowTitle (PoE2).
The regional Simplified Chinese captions use Tencent game images. The international
Chinese variants come from PoEDB's Simplified client table and the international
Traditional-to-Simplified conversion (https://www.caimogu.cc/post/1666575.html).
"""

import argparse
import csv
import struct
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont, features


ASSETS = Path(__file__).resolve().parents[1] / "assets" / "game-headers"
# Panel/Title in metadata/ui/uisettings[.<language>].xml. Russian uses the
# clients' first Cyrillic fallback because Optimus has no Cyrillic glyphs.
FACES = {
    "japanese": ("koruri-regular", 41),
    "korean": ("spoqahansansneo-regular-poe", 42),
    "russian": ("frizquadrataitc", 39),
    "thai": ("kanit-regular", 50),
    "traditional chinese": ("notosanscjktc-regular", 48),
    "turkish": ("optimusprincepssemibold-tr-tr", 41),
}


def face(game, language):
    if language == "korean (legacy)":
        return FACES["korean"]
    if language.startswith("simplified chinese (international"):
        return ("notosanssc-regular", 48)
    if language == "simplified chinese":
        return ("hkyt", 38) if game == "poe1" else ("fzfwzhuziaoldmincho-e", 42)
    if language in {"french", "spanish", "portuguese"} or (game, language) == ("poe2", "german"):
        return ("fontin-smallcaps", 39)
    return FACES.get(language, ("optimusprincepssemibold", 39))


def measure(text, path, pixels, bold, snap):
    font = ImageFont.truetype(str(path), pixels)
    ink = Image.new("L", (int(font.getlength(text)) + 2 * pixels, 3 * pixels))
    draw = ImageDraw.Draw(ink)
    # Native renderers can round each advance to a device pixel. Keep complex
    # scripts in one shaped run, including the marks above and below Thai letters.
    if snap and text.isascii():
        x = pixels
        for char in text:
            draw.text((x, pixels), char, fill=255, font=font, stroke_width=bold)
            x += round(font.getlength(char))
    else:
        draw.text((pixels, pixels), text, fill=255, font=font, stroke_width=bold)
    return ink.crop(ink.getbbox())


def fingerprints(ink, font_size, pixels):
    # The half-size capture can blend the serifs into the plaque. Measure the
    # remaining visible contours at both native and averaged pixel densities.
    for scale in (1, 0.75 * font_size / pixels):
        size = tuple(max(1, round(n * scale)) for n in ink.size)
        reduced = ink.resize(size, Image.Resampling.BILINEAR)
        for cutoff in (10, 65):
            visible = reduced.point(lambda value: max(0, value - cutoff))
            shape = visible.crop(visible.getbbox())
            yield shape.resize((48, 8), Image.Resampling.BILINEAR).tobytes()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("poe1", type=Path)
    parser.add_argument("poe2", type=Path)
    args = parser.parse_args()
    if not features.check("raqm"):
        parser.error("Pillow needs RAQM to shape localized game text")
    entries = {}
    with (ASSETS / "titles.tsv").open(encoding="utf-8", newline="") as source:
        for row in csv.DictReader(source, delimiter="\t"):
            game, language = row["game"], row["language"]
            name, point_size = face(game, language)
            directory = args.poe2 if language.startswith("simplified chinese (international") else getattr(args, game)
            path = directory / (name + ".ttf")
            # Calibrated on the game plaques at a 720px capture height.
            # Gemcutting uses smaller lettering than the ordinary side panels.
            for key, group in zip(
                ("passive", "refund", "inventory", "skills_or_character", "gemcutting"),
                (1, 1, 2, 4, 0) if game == "poe1" else (8, 8, 16, 32, 64),
            ):
                label = row[key]
                if not group or not label:
                    continue
                # English has measured native reference glyphs and thresholds.
                # PoE1 Refund and Character are the two additional title cases.
                if language == "english" and not (game == "poe1" and key in ("refund", "skills_or_character")):
                    continue
                font_size = point_size * (0.335 if key == "gemcutting" else 0.39)
                bold = name == "fontin-smallcaps" and (game == "poe1" or language == "spanish")
                variants = [(path, round(2 * font_size), True), (path, round(3 * font_size), False)]
                if (game, language) == ("poe2", "simplified chinese"):
                    # The mainland client uses its D and E faces for native UI text.
                    for font in (path, path.with_name("fzfwzhuziaoldmincho-d.ttf")):
                        variants.extend((font, px, False) for px in (13, 19, 26))
                for font_path, pixels, snap in variants:
                    for stroke in range(1 + int(bold)):
                        ink = measure(label, font_path, pixels, stroke, snap)
                        width = round(4 * ink.width * font_size / pixels)
                        height = round(4 * ink.height * font_size / pixels)
                        for density in fingerprints(ink, font_size, pixels):
                            record = (width, height, density)
                            entries[record] = entries.get(record, 0) | group
    # Native captures also cover the historical regional rasterizers. Only
    # the silhouettes of the words are included. Each row is one caption.
    # CN tree: https://i.17173cdn.com/2fhnvk/YWxqaGBf/cms3/EVIuUMbtAqshqbb.png
    # TW refund: https://truth.bahamut.com.tw/s01/202505/forum/82273/319d7d72c4883383c1f286ba40b952a4.JPG
    # Korean Inventory: Kakao native client capture, December 2024 (p2ko-sk-02)
    # Korean Gemcutting: https://cdn.gametoc.co.kr/news/photo/202412/87020_263171_5316.png
    # German Gemcutting: https://images.mein-mmo.de/medien/2024/12/gemmen-anzeigen-lassen-path-of-exile-2.jpg
    # The same Korean client displays English “Skills” in its localized face.
    native = Image.open(ASSETS / "native-ink.png").convert("L")
    for i, (group, scale) in enumerate(((8, 608 / 720), (8, 1.5), (16, 1.5), (64, 0.605), (64, 1.0), (32, 1.5))):
        cell = native.crop((0, i * 32, native.width, (i + 1) * 32))
        strokes = cell.crop(cell.getbbox())
        for density in fingerprints(strokes, 1, 1):
            entries[round(4 * strokes.width / scale), round(4 * strokes.height / scale), density] = group
    with (ASSETS / "ink.bin").open("wb") as output:
        for (width, height, density), groups in entries.items():
            output.write(struct.pack("<BHB", groups, width, height))
            output.write(density)


if __name__ == "__main__":
    main()
