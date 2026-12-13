"""Builds LastResortTest.ttf: one box glyph mapped to every code point by a format 13 `cmap`
subtable, with the last resort font bit set in the `head` flags, like macOS's LastResort.otf.

Usage: python3 make_last_resort_test.py LastResortTest.ttf
"""

import sys

from fontTools.fontBuilder import FontBuilder
from fontTools.misc.timeTools import timestampFromString
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib.tables._c_m_a_p import CmapSubtable

LAST_RESORT_FONT = 1 << 14
TIMESTAMP = timestampFromString("Tue Dec  1 00:00:00 2026")


def rectangle(pen, x0, y0, x1, y1, clockwise):
    corners = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)]
    if not clockwise:
        corners = [corners[0]] + corners[:0:-1]
    pen.moveTo(corners[0])
    for corner in corners[1:]:
        pen.lineTo(corner)
    pen.closePath()


def box():
    pen = TTGlyphPen(None)
    rectangle(pen, 100, 0, 500, 700, clockwise=True)
    rectangle(pen, 150, 50, 450, 650, clockwise=False)
    return pen.glyph()


def main(path):
    fb = FontBuilder(1000, isTTF=True)
    fb.font.recalcTimestamp = False
    fb.setupGlyphOrder([".notdef", "box"])
    fb.setupCharacterMap({})
    fb.setupGlyf({".notdef": TTGlyphPen(None).glyph(), "box": box()})
    fb.setupHorizontalMetrics({".notdef": (600, 0), "box": (600, 100)})
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable(
        {
            "familyName": "Last Resort Test",
            "styleName": "Regular",
            "psName": "LastResortTest-Regular",
        }
    )
    fb.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200)
    fb.setupPost()

    subtable = CmapSubtable.newSubtable(13)
    subtable.platformID = 0
    subtable.platEncID = 4
    subtable.language = 0
    subtable.cmap = dict.fromkeys(range(0x110000), "box")
    fb.font["cmap"].tables = [subtable]

    head = fb.font["head"]
    head.flags |= LAST_RESORT_FONT
    head.created = head.modified = TIMESTAMP
    fb.save(path)


if __name__ == "__main__":
    main(sys.argv[1])
