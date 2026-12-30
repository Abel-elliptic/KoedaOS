#!/bin/bash
# 更新用の一覧と署名を作る。鍵は開発者だけが保管し、リポジトリには入れない。
#   鍵の作成: build/release.sh keygen <秘密鍵の保存先>
#   署名:     build/release.sh sign <秘密鍵> <出力先> [variant]
set -euo pipefail
cd "$(dirname "$0")/.."
. build/config
pub() { openssl pkey -in "$1" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d " \n"; }
case "${1:-}" in
  keygen)
    [ ! -e "$2" ] || { echo "すでにあります: $2" >&2; exit 1; }
    case "$(realpath -m "$2")" in "$PWD"/*) echo "リポジトリの外に保存してください" >&2; exit 1 ;; esac
    (umask 077; openssl genpkey -algorithm ed25519 -out "$2")
    mkdir -p build/keys; pub "$2" > build/keys/update.pub; echo "公開鍵: build/keys/update.pub" ;;
  sign)
    key=$2 dst=$3 src=out/${4:-release} v=${RELEASE_VERSION:-$VERSION}
    mkdir -p "$dst"; items=
    for p in root:root.squashfs kernel:vmlinuz initrd:initrd.img; do
      f=${p#*:}; n=koedaos-$v-$f; cp "$src/$f" "$dst/$n"
      items+=",\"${p%%:*}\":{\"name\":\"$n\",\"size\":$(stat -c %s "$dst/$n"),\"sha256\":\"$(sha256sum "$dst/$n" | cut -d' ' -f1)\"}"
    done
    printf '{"version":"%s"%s}' "$v" "$items" > "$dst/update.json"
    t=$(mktemp); trap 'rm -f "$t"' EXIT
    { printf 'koedaos-update-v1\n'; cat "$dst/update.json"; } > "$t"
    openssl pkeyutl -sign -rawin -inkey "$key" -in "$t" | od -An -v -tx1 | tr -d " \n" > "$dst/update.json.sig" ;;
  *) sed -n 2,4p "$0"; exit 1 ;;
esac
