#!/bin/bash
# Debianの署名済みパッケージから基本システムを作る。結果は out/base.tar
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p out
pk=$(sed 's/#.*//' build/packages.txt | tr -s ' \n' ',' | sed 's/^,//;s/,$//' | sed 's/dbus-user-session-,//')
key=/usr/share/keyrings/debian-archive-keyring.gpg
cat > out/sources.list <<S
deb [signed-by=$key] https://deb.debian.org/debian trixie main non-free-firmware non-free
deb [signed-by=$key] https://deb.debian.org/debian trixie-updates main non-free-firmware
deb [signed-by=$key] https://deb.debian.org/debian-security trixie-security main non-free-firmware
S
# mmdebstrapが内部で使うtarだけを標準のものにする。絶対パスのリンクを正しく残すため
mkdir -p out/stdtar; ln -sf /usr/bin/tar out/stdtar/tar
PATH="$PWD/out/stdtar:$PATH" mmdebstrap --mode=root --variant=minbase --architectures=amd64 \
  --aptopt='APT::Install-Recommends "false"' \
  --aptopt='Acquire::Retries "3"' \
  --dpkgopt='path-exclude=/usr/share/doc/*' --dpkgopt='path-include=/usr/share/doc/*/copyright' \
  --dpkgopt='path-exclude=/usr/share/man/*' --dpkgopt='path-exclude=/usr/share/info/*' \
  --dpkgopt='path-exclude=/usr/share/lintian/*' \
  --include="$pk" trixie out/base.tar out/sources.list
