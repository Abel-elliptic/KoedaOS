#!/usr/bin/env python3
"""画面用の細い書体を作る。M PLUS 1 Lightから、画面で使う文字だけを抜き出す(Debianのfonts-mplusが必要)。
文言を変えたら実行し直す。足りない文字はBIZ UDPゴシックで表示される。"""
import os
from fontTools import subset
from fontTools.ttLib import TTFont
R = os.path.dirname(os.path.dirname(os.path.abspath(__file__))) + '/crates/ui/'
t = set(open(R + 'ui/app.slint').read() + open(R + 'src/main.rs').read()) | {chr(c) for r in ((0x20, 0x7f), (0x3041, 0x3097), (0x30a0, 0x3100)) for c in range(*r)} | set('●…→')
f = TTFont('/usr/share/fonts/opentype/mplus/Mplus1-Light.otf')
o = subset.Options(); o.hinting = False; o.layout_features = ['kern', 'palt']; s = subset.Subsetter(o); s.populate(text=''.join(t)); s.subset(f)
for n in list(f['name'].names):
    if n.nameID in (1, 4, 16): f['name'].setName('Koeda Light', n.nameID, n.platformID, n.platEncID, n.langID)
    elif n.nameID in (2, 17): f['name'].setName('Regular', n.nameID, n.platformID, n.platEncID, n.langID)
    elif n.nameID == 6: f['name'].setName('KoedaLight', 6, n.platformID, n.platEncID, n.langID)
f['OS/2'].usWeightClass = 400
c = f['CFF '].cff; c.fontNames[0] = 'KoedaLight'; c.topDictIndex[0].FamilyName = 'Koeda Light'; c.topDictIndex[0].FullName = 'Koeda Light'
f.save(R + 'ui/koeda-light.otf'); print(os.path.getsize(R + 'ui/koeda-light.otf') // 1024, 'KB', len(t), '字')
