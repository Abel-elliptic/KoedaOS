#!/bin/bash
# 基本システムにKoedaOSの部品を足し、不要なものを削ってsquashfsにする。
# 使い方: build/rootfs.sh [dev]   devを付けると、試験用にシリアルの管理シェルが付く(配布禁止)
set -euo pipefail
cd "$(dirname "$0")/.."
. build/config
variant=${1:-release}
work=out/root-$variant; out=out/$variant
rm -rf "$work" "$out"; mkdir -p "$work" "$out"
# base.tarはDebianの署名済みパッケージから自分で作ったもの。絶対パスのリンクが要るので標準のtarを使う。
# 展開後の書き込みと削除は、リンクが作業環境側を指さないよう、すべてchrootの中で行う。
/usr/bin/tar -C "$work" --xattrs -xpf out/base.tar
stage=$work/.stage; mkdir "$stage"
cp -r --no-preserve=ownership rootfs/. "$stage"/
install -m755 target/release/koedad "$stage/usr/libexec/koedad"
install -m755 target/release/koeda-ui target/release/koeda-panel "$stage/usr/bin/"
echo "$VERSION" > "$stage/usr/share/koeda/version"
if [ -f build/keys/update.pub ]; then
  cp build/keys/update.pub "$stage/usr/share/koeda/update.pub"; echo "$UPDATE_URL" > "$stage/usr/share/koeda/update.url"
fi
cat > "$stage/etc/os-release" <<E2
NAME="$NAME"
ID=koedaos
ID_LIKE=debian
VERSION_ID=$VERSION
PRETTY_NAME="$NAME $VERSION"
E2
echo koeda > "$stage/etc/hostname"
printf '127.0.0.1 localhost koeda\n::1 localhost\n' > "$stage/etc/hosts"
: > "$stage/etc/machine-id"; : > "$stage/etc/fstab"
if [ "$variant" = dev ]; then
  mkdir -p "$stage/etc/systemd/system/multi-user.target.wants"
  cat > "$stage/etc/systemd/system/koeda-dev.service" <<'D'
[Service]
TimeoutStopSec=1
ExecStart=/bin/bash --norc --noprofile
Environment=PS1=DEV# TERM=dumb HOME=/root
StandardInput=tty-force
StandardOutput=tty
StandardError=tty
TTYPath=/dev/ttyS0
Restart=always
[Install]
WantedBy=multi-user.target
D
  install -m755 target/release/examples/ctl "$stage/usr/bin/koeda-ctl"
  ln -s ../koeda-dev.service "$stage/etc/systemd/system/multi-user.target.wants/"
fi

mount -t proc proc "$work/proc"; trap 'umount "$work/proc" 2>/dev/null || true' EXIT
chroot "$work" /bin/bash -euo pipefail <<'C'
export PATH=/usr/sbin:/usr/bin LC_ALL=C DEBIAN_FRONTEND=noninteractive
cp -rT --remove-destination --no-dereference /.stage /; rm -rf /.stage
groupadd -g 1000 koeda; useradd -u 1000 -g koeda -G video,render,input -M -d /home/koeda -s /usr/sbin/nologin koeda
groupadd -g 1001 web;   useradd -u 1001 -g web -M -d /home/web -s /usr/sbin/nologin web
passwd -l root >/dev/null; usermod -s /usr/sbin/nologin root
mkdir -p /home/koeda /home/web /data /media /var/lib/iwd /var/lib/bluetooth
chown koeda:koeda /home/koeda; chown web:web /home/web; chmod 700 /home/koeda /home/web
printf 'ja_JP.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n' > /etc/locale.gen; locale-gen >/dev/null
systemctl enable -q koedad koeda-session systemd-networkd systemd-resolved systemd-timesyncd nftables
systemctl set-default -q multi-user.target
systemctl disable -q iwd bluetooth 2>/dev/null || true
systemctl mask -q getty@.service serial-getty@.service console-getty.service getty.target ctrl-alt-del.target \
  apt-daily.timer apt-daily-upgrade.timer dpkg-db-backup.timer e2scrub_all.timer e2scrub_reap.service fstrim.timer \
  systemd-networkd-wait-online.service systemd-pstore.service systemd-random-seed.service systemd-firstboot.service \
  emergency.service rescue.service debug-shell.service systemd-hibernate.service systemd-hybrid-sleep.service \
  systemd-suspend-then-hibernate.service alsa-restore.service alsa-state.service sys-kernel-debug.mount \
  ldconfig.service systemd-hwdb-update.service systemd-journal-catalog-update.service systemd-update-done.service systemd-sysusers.service \
  user@.service systemd-hostnamed.socket \
  sys-kernel-tracing.mount dev-mqueue.mount dev-hugepages.mount systemd-update-utmp.service systemd-journal-flush.service
ln -sf /run/systemd/resolve/stub-resolv.conf /etc/resolv.conf
fc-cache -s >/dev/null 2>&1
sed -i 's/^MODULES=.*/MODULES=list/;s/^COMPRESS=.*/COMPRESS=zstd/;s/^#* *COMPRESSLEVEL=.*/COMPRESSLEVEL=12/' /etc/initramfs-tools/initramfs.conf
rm -f /usr/share/initramfs-tools/hooks/cryptroot* /boot/initrd*
k=$(ls /lib/modules); update-initramfs -c -k "$k" >/dev/null
# 権限昇格に使えるsetuid/setgidと、ファイルの特別な権限をすべて外す
find / -xdev -perm /6000 -type f -exec chmod a-s {} +
C
umount "$work/proc"; trap - EXIT

k=$(ls "$work/lib/modules")
cp "$work/boot/vmlinuz-$k" "$out/vmlinuz"; cp "$work/boot/initrd.img-$k" "$out/initrd.img"
# 脆弱性の照合と部品表のために、入っているパッケージの一覧を残す
dpkg-query --admindir="$work/var/lib/dpkg" -W -f '${Package}\t${Version}\t${source:Package}\t${source:Version}\n' > "$out/packages.tsv"
install -m644 "$out/packages.tsv" "$work/usr/share/koeda/packages.tsv"

# ---- 削る ----
chroot "$work" /bin/bash -euo pipefail <<'C'
cd /
  rm -rf boot/* var/cache/* var/lib/apt var/log/* usr/share/{lintian,bug,man,info,help,doc-base,gtk-doc,i18n/locales,common-licenses.bak} \
    usr/share/{bash-completion,zsh,applications/*.bak,initramfs-tools,perl*,pixmaps} usr/lib/x86_64-linux-gnu/{perl*,gconv/*.bak} \
    usr/lib/chromium/libVkLayer_khronos_validation.so usr/share/icons/hicolor
  # パッケージ管理は使わない(更新はOS全体の差し替え)
  rm -rf usr/bin/{apt*,dpkg*,perl*} usr/lib/apt usr/lib/dpkg var/lib/dpkg/{info,triggers,updates}
  find usr/lib/chromium/locales -name '*.pak*' ! -name 'ja.*' ! -name 'ja_*' ! -name 'en-US*' ! -name 'en-GB*' -delete
  find usr/share/locale -mindepth 1 -maxdepth 1 ! -name 'ja*' ! -name 'en*' ! -name locale.alias -exec rm -rf {} +
  # 使わない種類のカーネル部品
  rm -rf usr/lib/modules/*/kernel/{arch/x86/kvm,virt,drivers/parport,sound/firewire,drivers/{infiniband,isdn,media/{pci,tuners,dvb-frontends},firewire,scsi/{lpfc,qla2xxx,mpt3sas,megaraid,bfa},net/{ethernet/{mellanox,chelsio,netronome,broadcom/bnx2x,qlogic,cavium,sfc},hamradio,arcnet,can},gpu/drm/{nouveau,amd},staging,comedi},fs/{ocfs2,gfs2,ceph,smb,nfs,nfsd,afs,coda,orangefs,jfs,ntfs,reiserfs,ufs,hfs,hfsplus,minix,sysv,bcachefs,btrfs,xfs,f2fs,nilfs2},net/{sctp,dccp,tipc,rds,ax25,netrom,rose,can,batman-adv,ceph,openvswitch,mpls,smc}}
  rm -rf usr/lib/firmware/{nvidia,amdgpu,radeon,qcom,mrvl/prestera,netronome,liquidio,mellanox,cavium,cxgb*,qed,bnx2x*}
  rm -f usr/lib/udev/rules.d/90-alsa-restore.rules
  # Xwaylandは使わないが、消すとlabwcが起動しないので残す
  find usr/lib/firmware -xtype l -delete
C
chroot "$work" /usr/sbin/depmod "$k"
mksquashfs "$work" "$out/root.squashfs" -noappend -comp zstd -Xcompression-level "${ZLEVEL:-19}" -b 256K -quiet -no-progress
size=$(stat -c %s "$out/root.squashfs")
[ "$size" -le $((SLOT_MB << 20)) ] || { echo "システム領域に収まりません: $size" >&2; exit 1; }
du -sm "$work" | cut -f1 | xargs echo "展開後MB:"; ls -l "$out"
