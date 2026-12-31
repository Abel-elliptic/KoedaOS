#!/bin/bash
# OSと同じ画面をブラウザで試せる1枚のHTMLを作る。wasm32のRustとwasm-bindgen-cli(Cargo.lockと同じ版)が必要。
set -euo pipefail
cd "$(dirname "$0")/.."
. build/config
cargo build --profile demo -p koeda-ui --target wasm32-unknown-unknown
mkdir -p out/demo
wasm-bindgen --target no-modules --no-typescript --out-dir out/demo target/wasm32-unknown-unknown/demo/koeda-ui.wasm
python3 - "$VERSION" <<'P'
import base64, gzip, re, sys
b = lambda p: open(p, 'rb').read()
t = b('demo/template.html').decode()
glue = b('out/demo/koeda-ui.js').decode()
assert '</script' not in glue
for k, v in {'@HOLIDAYS@': str([int(x) for x in re.findall(r'\b20\d{6}\b', open('crates/common/src/schedule.rs').read().split('OFFICIAL: &[u32] = &[')[1].split(']')[0]) if int(x) > 20260000]), '@WALL@': 'data:image/jpeg;base64,' + base64.b64encode(b('rootfs/usr/share/koeda/wallpaper.jpg')).decode(), '@LOGO@': 'data:image/png;base64,' + base64.b64encode(b('crates/ui/ui/logo-white.png')).decode(), '@GLUE@': glue, '@VERSION@': sys.argv[1],
             '@WASM@': base64.b64encode(gzip.compress(b('out/demo/koeda-ui_bg.wasm'), 9)).decode()}.items():
    assert k in t, k; t = t.replace(k, v)
open('out/demo/index.html', 'w').write(t); print(len(t) // 1024, 'KB')
P
