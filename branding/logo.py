#!/usr/bin/env python3
"""ロゴのSVGを作る。使い方: logo.py <Outfit Thin(weight 100)のフォント>
字形はOutfit(SIL Open Font License 1.1)。いちばん細い字だけで、超軽量を表す。"""
import os, sys
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
D = os.path.dirname(os.path.abspath(__file__))
f = TTFont(sys.argv[1]); gs, cm = f.getGlyphSet(), f.getBestCmap(); k = 1000 / f['head'].unitsPerEm; x, d = 0, ''
for c in 'koeda':
    p = SVGPathPen(gs, lambda v: f'{v:.1f}'.rstrip('0').rstrip('.'))
    gs[cm[ord(c)]].draw(TransformPen(p, (k, 0, 0, -k, x, 760))); d += p.getCommands(); x += gs[cm[ord(c)]].width * k - 25
for name, col in (('logo', '#111'), ('logo-white', '#fff')):
    open(f'{D}/{name}.svg', 'w').write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {x + 25:.0f} 800" fill="{col}"><title>Koeda</title><path d="{d}"/></svg>\n')
