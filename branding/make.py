#!/usr/bin/env python3
"""ロゴ案と壁紙案のSVGを作る。形はすべてここで計算し、外部の素材は使わない。"""
import math, os
D = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'proposals')
INK, LEAF, YOUNG, PAPER = '#23312a', '#2f7d4f', '#8cc152', '#f6f8f5'

def leaf(x, y, ang, ln, wid, fill, op=1, vein=None):
    """根元(x,y)から角度ang(度、上が90)へ伸びる葉"""
    a = math.radians(ang); ux, uy = math.cos(a), -math.sin(a); nx, ny = -uy, ux
    p = lambda t, s: (x + ux * ln * t + nx * wid * s, y + uy * ln * t + ny * wid * s)
    f = lambda q: f'{q[0]:.1f} {q[1]:.1f}'
    d = f'M{x:.1f} {y:.1f}C{f(p(.18, .62))} {f(p(.68, .66))} {f(p(1, 0))}C{f(p(.68, -.5))} {f(p(.22, -.56))} {x:.1f} {y:.1f}Z'
    s = f'<path d="{d}" fill="{fill}" opacity="{op}"/>'
    if vein: s += f'<path d="M{f(p(.08, 0))}Q{f(p(.5, .06))} {f(p(.8, .01))}" stroke="{vein}" stroke-width="{max(1.5, wid * .06):.1f}" fill="none" stroke-linecap="round" opacity=".55"/>'
    return s

def svg(name, w, h, body, defs=''):
    open(f'{D}/{name}.svg', 'w').write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">{defs}{body}</svg>\n')

line = lambda d, w, c=INK: f'<path d="{d}" fill="none" stroke="{c}" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"/>'

# A: 枝のK。幹から枝が分かれてKになり、上の枝先に葉が1枚
svg('logo-a-branch-k', 256, 256,
    line('M78 38V218', 26) + line('M78 150C112 142 134 122 150 96', 22) + line('M104 139C132 154 154 182 172 218', 22) + leaf(146, 104, 52, 100, 58, LEAF))
# B: 窓と小枝。ブラウザの窓から1本だけ枝が外へ伸びる
svg('logo-b-window', 256, 256,
    line('M152 60H64A28 28 0 0 0 36 88V192A28 28 0 0 0 64 220H180A28 28 0 0 0 208 192V132', 20) +
    f'<circle cx="70" cy="94" r="8" fill="{INK}"/><circle cx="96" cy="94" r="8" fill="{INK}"/>' +
    line('M92 188C126 176 154 146 176 96', 16, LEAF) + leaf(174, 100, 58, 82, 50, LEAF) + leaf(142, 150, 172, 58, 38, YOUNG))
# C: スティックPCの芽。差し込んだ機器から双葉が出る
svg('logo-c-stick', 256, 256,
    f'<rect x="86" y="118" width="84" height="96" rx="20" fill="{INK}"/><rect x="104" y="204" width="48" height="34" rx="5" fill="{INK}"/>'
    f'<rect x="114" y="218" width="9" height="10" rx="2" fill="{PAPER}"/><rect x="133" y="218" width="9" height="10" rx="2" fill="{PAPER}"/>' +
    line('M128 124V84', 12, LEAF) + leaf(128, 90, 38, 92, 56, LEAF) + leaf(128, 90, 146, 74, 46, YOUNG))
# D: 一筆の小枝。印を使わず、線1本と葉2枚だけ
svg('logo-d-twig', 256, 256,
    line('M62 206C96 176 128 134 158 70', 16) + leaf(154, 80, 62, 66, 42, LEAF) + leaf(124, 132, 8, 92, 54, LEAF) + leaf(98, 170, 150, 70, 42, YOUNG))

# ---- 壁紙 1920x1080 ----
W, H = 1920, 1080
def twig(x, y, s, pts, stem, c1, c2, vein=None):
    """相対座標の枝。pts=[(x,y,角度,長さ,幅,色番号)]"""
    g = line(f'M{x} {y}C{x + 120 * s:.0f} {y - 90 * s:.0f} {x + 230 * s:.0f} {y - 240 * s:.0f} {x + 290 * s:.0f} {y - 430 * s:.0f}', 9 * s, stem)
    for px, py, a, l, w, c in pts: g += leaf(x + px * s, y + py * s, a, l * s, w * s, c1 if c else c2, vein=vein)
    return g
TW = [(288, -424, 74, 120, 62, 1), (262, -350, 18, 150, 78, 1), (240, -300, 150, 128, 66, 0), (196, -220, 8, 158, 80, 1), (158, -165, 158, 122, 62, 0), (104, -100, -4, 120, 58, 0)]

# 1: 余白。ほとんど何もない紙に、小枝が1本
svg('wall-1-yohaku', W, H, f'<rect width="{W}" height="{H}" fill="#f3f6f1"/>' + twig(1330, 900, 1.15, TW, '#4b5b50', LEAF, YOUNG, '#f3f6f1'))
# 2: 朝の窓。窓枠ごしの朝。ブラウザは外を見る窓
sun = '<circle cx="1180" cy="430" r="118" fill="#fff4d2"/>'
hills = ''.join(f'<path d="{d}" fill="{c}"/>' for d, c in [
    ('M0 700C300 600 560 660 860 610S1500 520 1920 640V1080H0Z', '#a9cdb6'),
    ('M0 800C360 700 640 800 980 730S1600 700 1920 770V1080H0Z', '#6fa886'),
    ('M0 920C320 850 700 930 1060 870S1640 850 1920 910V1080H0Z', '#3c7f5a')])
svg('wall-2-window', W, H, f'<rect width="{W}" height="{H}" fill="#dcebe6"/>' + sun + hills +
    twig(150, 1085, 1.5, TW, '#1f3b2c', '#1f5a3a', '#2f7d4f'))
# 3: 夜の枝。暗い部屋でもまぶしくない
stars = ''.join(f'<circle cx="{(i * 397 + 83) % W}" cy="{(i * 211 + 47) % 620}" r="{1.2 + (i * 7 % 5) * .35:.1f}" fill="#dfe9e0" opacity="{.25 + (i * 13 % 6) * .1:.2f}"/>' for i in range(70))
svg('wall-3-night', W, H, f'<rect width="{W}" height="{H}" fill="#16211c"/>' + stars + '<circle cx="1500" cy="250" r="74" fill="#eef3e6"/><circle cx="1530" cy="232" r="66" fill="#16211c"/>' +
    twig(1180, 1090, 1.75, TW, '#50685a', '#3f8a5f', '#2b5f43'))
# 4: 木漏れ日。葉の影だけを大きく重ねる
sh = ''.join(leaf(x, y, a, l, w, c, o) for x, y, a, l, w, c, o in [
    (-60, 1000, 38, 900, 420, '#7fb58f', .55), (420, 1180, 74, 860, 380, '#a9d08a', .5), (1980, 1120, 128, 980, 440, '#5f9f78', .5),
    (2000, 420, 172, 760, 320, '#a9d08a', .45), (900, -120, -58, 640, 280, '#7fb58f', .4), (120, -80, -30, 620, 270, '#c9dfa0', .55)])
svg('wall-4-komorebi', W, H, f'<rect width="{W}" height="{H}" fill="#e9f2dd"/>' + sh)
