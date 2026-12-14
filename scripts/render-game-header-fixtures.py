#!/usr/bin/env python3
"""Regenerate the independent Pango/Cairo title sheets with the PoE2 client's extracted font directory.

    python3 scripts/render-game-header-fixtures.py /path/to/extracted/art/2dart/fonts

Requires PyGObject, Pycairo, PangoCairo, Pillow and Fontconfig. The reference
sheet uses Pango's native shaping and hinted glyph placement. The production
measurements in generate-game-headers.py use Pillow/FreeType and a different
sampling path. Font registration and caches are private to this process.
"""

import argparse
import csv
import os
import tempfile
from pathlib import Path
from xml.sax.saxutils import escape

import cairo
import gi
from PIL import Image

gi.require_version("Pango", "1.0")
gi.require_version("PangoCairo", "1.0")
from gi.repository import Pango, PangoCairo

ROOT = Path(__file__).resolve().parents[1]
KEYS = ["passive", "refund", "inventory", "skills_or_character", "gemcutting"]
FACES = {
    "japanese": ("Koruri", 41), "korean": ("Spoqa Han Sans Neo", 42),
    "russian": ("FrizQuadrataITC", 39), "thai": ("Kanit", 50),
    "traditional chinese": ("Noto Sans CJK TC", 48),
    "turkish": ("OptimusPrincepsSemiBold-tr-TR", 41),
}


def write_sheet(rows, filename):
    width, height = 400, 55
    atlas = Image.new("L", (5 * width, len(rows) * height))
    for row, entry in enumerate(rows):
        game, language = entry["game"], entry["language"]
        family, size = FACES.get(language, ("OptimusPrincepsSemiBold", 39))
        if language == "korean (legacy)":
            family, size = FACES["korean"]
        bold = False
        if language.startswith("simplified chinese (international"):
            family, size = "Noto Sans SC", 48
        elif language == "simplified chinese":
            family, size = ("DFPYuanW7-GB", 38) if game == "poe1" else ("FZFWZhuZiAOldMinchoE_POE2", 42)
        elif language in {"french", "spanish", "portuguese"} or (game, language) == ("poe2", "german"):
            family = "Fontin SmallCaps"
            bold = game == "poe1" or language == "spanish"
        for column, key in enumerate(KEYS):
            if not entry[key]:
                continue
            surface = cairo.ImageSurface(cairo.FORMAT_A8, width, height)
            context = cairo.Context(surface)
            options = cairo.FontOptions()
            options.set_hint_style(cairo.HINT_STYLE_SLIGHT)
            options.set_antialias(cairo.ANTIALIAS_GRAY)
            context.set_font_options(options)
            layout = PangoCairo.create_layout(context)
            font = Pango.FontDescription()
            font.set_family(family)
            font.set_weight(Pango.Weight.BOLD if bold else Pango.Weight.NORMAL)
            pixels = 2 * size * (0.335 if key == "gemcutting" else 0.39)
            font.set_absolute_size(round(Pango.SCALE * pixels))
            layout.set_font_description(font)
            layout.set_text(entry[key], -1)
            extents, _ = layout.get_pixel_extents()
            context.move_to((width - extents.width) // 2 - extents.x, (height - extents.height) // 2 - extents.y)
            context.set_source_rgba(1, 1, 1, 1)
            PangoCairo.show_layout(context, layout)
            surface.flush()
            tile = Image.frombytes("L", (width, height), bytes(surface.get_data()), "raw", "L", surface.get_stride())
            atlas.paste(tile, (column * width, row * height))
    atlas.save(ROOT / "tests" / "fixtures" / filename, optimize=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fonts", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        cache = Path(tmp)
        config = cache / "fonts.conf"
        config.write_text(f'<fontconfig><dir>{escape(str(args.fonts.resolve()))}</dir><cachedir>{escape(tmp)}</cachedir></fontconfig>')
        os.environ["FONTCONFIG_FILE"] = str(config)
        with (ROOT / "assets/game-headers/titles.tsv").open(encoding="utf-8", newline="") as source:
            write_sheet(list(csv.DictReader(source, delimiter="\t")), "localized-game-headings.png")
        alternatives = [
            ("french", ["Talents actifs", "Remplacement", "Invitations", "Attributs", "Artisanat de cartes"]),
            ("german", ["Aktive Fertigkeiten", "Punkte sortieren", "Inventarliste", "Charakter", "Gemmenschmiede"]),
            ("traditional chinese", ["天賦樹", "重置技能點數", "倉庫", "角色", "寶石鑲嵌"]),
        ]
        write_sheet([dict(game="poe2", language=lang, **dict(zip(KEYS, words))) for lang, words in alternatives], "localized-distractors.png")


if __name__ == "__main__":
    main()
