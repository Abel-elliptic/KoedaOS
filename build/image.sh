#!/bin/bash
# 起動できるディスクイメージを作る。BIOS、64ビットUEFI(Secure Boot対応)、32ビットUEFIのどれでも起動する。
# 使い方: build/image.sh [dev]
set -euo pipefail
cd "$(dirname "$0")/.."
. build/config
variant=${1:-release}; out=out/$variant; img=$out/koedaos-$VERSION.img
esp=$out/esp.img; t=$out/boot; rm -rf "$t"; mkdir -p "$t"

# Debianの署名が付いた起動プログラムを取り出す
fetch() {
  [ -f "out/deb/$1.deb" ] && return
  mkdir -p out/deb
  [ -f out/deb/Packages ] || for s in debian-security/dists/trixie-security debian/dists/trixie; do
    curl -fsS "https://deb.debian.org/$s/main/binary-amd64/Packages.xz" | xz -d; echo; done > out/deb/Packages
  local r; r=$(awk -v RS= -v p="$1" '$0 ~ "^Package: "p"\n"{f=h="";n=split($0,a,"\n");for(i=1;i<=n;i++){if(a[i]~/^Filename: /)f=substr(a[i],11);if(a[i]~/^SHA256: /)h=substr(a[i],9)}print f,h;exit}' out/deb/Packages)
  local base=debian; [[ $r == pool/updates/* ]] && base=debian-security
  curl -fsS -o "out/deb/$1.tmp" "https://deb.debian.org/$base/${r% *}"
  echo "${r#* }  out/deb/$1.tmp" | sha256sum -c --quiet
  mv "out/deb/$1.tmp" "out/deb/$1.deb"
}
for p in shim-signed shim-helpers-amd64-signed grub-efi-amd64-signed; do fetch $p; dpkg-deb -x out/deb/$p.deb "$t/x"; done

extra=; [ "$variant" = dev ] && extra="console=ttyS0 systemd.journald.forward_to_console=0"
sed "s/@EXTRA@/$extra/" build/grub.cfg > "$t/grub.cfg"
mods="part_gpt fat search search_fs_file configfile normal linux loadenv probe test echo all_video gzio"
grub-mkimage -O i386-efi -o "$t/BOOTIA32.EFI" -p /EFI/debian $mods efi_gop
grub-mkimage -O i386-pc -o "$t/core.img" -p '(,gpt2)/EFI/debian' $mods biosdisk
{ printf '# GRUB Environment Block\nslot=a\nnext=\ntries=0\n'; head -c 1024 /dev/zero | tr '\0' '#'; } | head -c 1024 > "$t/grubenv"

sectors() { echo $(($1 * 2048)); }
rm -f "$esp" "$img"; truncate -s "${ESP_MB}M" "$esp"
mkfs.vfat -F 32 -n KOEDA "$esp" >/dev/null
export MTOOLS_SKIP_CHECK=1
mmd -i "$esp" ::/EFI ::/EFI/BOOT ::/EFI/debian ::/koeda ::/koeda/a ::/koeda/b
mcopy -i "$esp" "$t/x/usr/lib/shim/shimx64.efi.signed" ::/EFI/BOOT/BOOTX64.EFI
mcopy -i "$esp" "$t/x/usr/lib/grub/x86_64-efi-signed/grubx64.efi.signed" ::/EFI/BOOT/grubx64.efi
mcopy -i "$esp" "$t/x/usr/lib/shim/mmx64.efi.signed" ::/EFI/BOOT/mmx64.efi
mcopy -i "$esp" "$t/BOOTIA32.EFI" ::/EFI/BOOT/BOOTIA32.EFI
mcopy -i "$esp" "$t/grub.cfg" ::/EFI/debian/grub.cfg
mcopy -i "$esp" "$t/grubenv" ::/koeda/grubenv
mcopy -i "$esp" "$out/vmlinuz" "$out/initrd.img" ::/koeda/a/

root_mb=$SLOT_MB
truncate -s $((1 + ESP_MB + root_mb + 1))M "$img"
sgdisk -Z "$img" >/dev/null 2>&1 || true
sgdisk -a 1 -n 1:34:2047 -t 1:ef02 -c 1:bios -a 2048 \
  -n "2:2048:+${ESP_MB}M" -t 2:ef00 -c 2:esp -n "3:0:+${root_mb}M" -t 3:8300 -c 3:koeda-a "$img" >/dev/null
dd if="$esp" of="$img" bs=1M seek=1 conv=notrunc,sparse status=none
dd if="$out/root.squashfs" of="$img" bs=1M seek=$((1 + ESP_MB)) conv=notrunc status=none
python3 - "$img" /usr/lib/grub/i386-pc/boot.img "$t/core.img" <<'P'
import struct, sys
img, boot, core = sys.argv[1:]
b, c = bytearray(open(boot, 'rb').read()), bytearray(open(core, 'rb').read())
lba = 34
c += bytes(-len(c) % 512)
assert len(c) // 512 <= 2048 - lba, 'core.img too big'
b[0x5c:0x64] = struct.pack('<Q', lba)                       # core.imgの位置
c[0x1f4:0x200] = struct.pack('<QHH', lba + 1, len(c) // 512 - 1, 0x820)
with open(img, 'r+b') as f:
    old = f.read(512)
    b[0x1b8:512] = old[0x1b8:512]                           # 保護用の区画表は残す
    f.seek(0); f.write(b)
    f.seek(lba * 512); f.write(c)
P
rm -f "$esp"
sgdisk -v "$img" | tail -2; ls -ls "$img"
# 配布用。更新用の空き領域はほぼゼロなので、圧縮すると約3分の1になる
if [ "$variant" = release ]; then xz -T2 -6 -c "$img" > "$img.xz"; ls -l "$img.xz"; (cd "$(dirname "$img")" && sha256sum "$(basename "$img")" "$(basename "$img").xz" > SHA256SUMS); fi
