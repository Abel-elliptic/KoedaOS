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
  # 使わない種類のカーネル部品。攻撃に使える入口も減る
  ( cd usr/lib/modules/*/kernel
    find fs -mindepth 1 -maxdepth 1 ! -name nls ! -name ext4 ! -name jbd2 ! -name mbcache.ko.xz ! -name fat ! -name exfat ! -name ntfs3 ! -name isofs ! -name overlayfs ! -name squashfs ! -name fuse ! -name configfs ! -name efivarfs ! -name autofs ! -name binfmt_misc.ko.xz -exec rm -rf {} +
    find net -mindepth 1 -maxdepth 1 ! -name netfilter ! -name mac80211 ! -name wireless ! -name bluetooth ! -name ipv4 ! -name ipv6 ! -name core ! -name rfkill ! -name qrtr ! -name packet ! -name llc ! -name 802 ! -name unix ! -name tls ! -name 6lowpan -exec rm -rf {} +
    find net/ipv4 net/ipv6 -mindepth 1 -maxdepth 1 ! -name netfilter ! -name 'tcp_bbr*' ! -name 'udp_tunnel*' ! -name 'ip6_udp_tunnel*' ! -name 'tunnel*' -exec rm -rf {} +
    find drivers/net -mindepth 1 -maxdepth 1 ! -name wireless ! -name ethernet ! -name usb ! -name phy ! -name mdio ! -name pcs ! -name 'mii*' ! -name 'mdio*' ! -name 'virtio_net*' ! -name 'net_failover*' ! -name vmxnet3 -exec rm -rf {} +
    find drivers/net/ethernet -mindepth 1 -maxdepth 1 ! -name intel ! -name realtek ! -name atheros ! -name broadcom ! -name marvell ! -name nvidia ! -name via ! -name asix ! -name jme.ko.xz ! -name silan ! -name sis -exec rm -rf {} +
    rm -rf drivers/net/ethernet/intel/{ice,i40e,iavf,ixgbe,ixgbevf,idpf,fm10k} drivers/net/ethernet/broadcom/{bnx2x,bnxt} drivers/net/ethernet/marvell/{octeontx2,octeon_ep,octeon_ep_vf,prestera}
    find drivers/media -mindepth 1 -maxdepth 1 ! -name mc ! -name cec ! -name rc -exec rm -rf {} +
    find drivers/scsi -mindepth 1 -maxdepth 1 ! -name 'sd_mod*' ! -name 'sg.*' ! -name 'scsi_mod*' ! -name 'scsi_common*' ! -name 'virtio_scsi*' -exec rm -rf {} +
    find drivers/md -mindepth 1 -maxdepth 1 ! -name 'dm-mod*' ! -name 'dm-crypt*' -exec rm -rf {} +
    # スティックPCに多いWi-Fi部品(RTL8723BS)のドライバーは、stagingの中にある
    find drivers/staging -mindepth 1 -maxdepth 1 ! -name rtl8723bs -exec rm -rf {} +
    rm -rf arch/x86/kvm virt sound/{firewire,xen,synth,isa,drivers/opl3,drivers/vx} \
      drivers/{parport,infiniband,isdn,firewire,comedi,target,atm,mtd,message,xen,vfio,vhost,edac,accel,iio,hv,fpga,ntb,nvdimm,dax,uio,w1,pcmcia,gnss,most,counter,nfc,tee,visorbus,greybus,net/ethernet/sfc} \
      drivers/gpu/drm/{nouveau,amd,radeon,mgag200,ast,vmwgfx,xe} drivers/block/{drbd,aoe,rbd*,nbd*,null_blk,rnbd,xen*,ublk*,floppy*,mtip32xx,pktcdvd*} drivers/nvme/target drivers/nvme/host/{nvme-tcp*,nvme-rdma*,nvme-fc*,nvme-fabrics*} drivers/usb/{gadget,atm,misc/sisusbvga,usbip,image} drivers/char/{ipmi,pcmcia,xillybus} drivers/input/{joystick,gameport,touchscreen/usbtouch*} )
  rm -rf usr/lib/firmware/{nvidia,amdgpu,radeon,qcom,mrvl/prestera,netronome,liquidio,mellanox,cavium,cxgb*,qed,bnx2x*,ath11k/{IPQ*,QCN*,WCN6750,QCA6698AQ},ath12k/{IPQ*,QCN*},ath10k/{WCN3990,QCA4019,QCA9984,QCA9888,QCA99X0},intel/{ice,qat*,ipu*,vsc,avs},qat*,mediatek/{mt81*,mt798*,mt799*,mt7915*,mt7916*,sof*,mt8*},ti/{vpdma*,tas*},ath9k_htc/.keep,cypress,dpaa2,s5p*,v4l*,dvb*,vpu*,ueagle*,go7007,cis,isci,phanfw*,ql2*,ct2*,ctfw*,cbfw*}
  # 使う部品のないライブラリ(GTK 2、パッケージ管理、つづり検査)
  rm -rf usr/lib/x86_64-linux-gnu/{libapt-*,libgtk-x11-2.0.*,libgdk-x11-2.0.*,gtk-2.0,libgtk2.0-0t64,libaspell.*,libpspell.*,enchant-2} usr/lib/aspell usr/share/{doc-base,sounds,wayland-sessions,games,vim,nano,emacs*}
  # 著作権表示(copyright)は配布に必要なので残す
  find usr/share/doc -type f ! -name copyright -delete; find usr/share/doc -type d -empty -delete
  rm -f usr/lib/udev/rules.d/90-alsa-restore.rules
  # Xwaylandは使わないが、消すとlabwcが起動しないので残す
  find usr/lib/firmware -xtype l -delete
C
build/check.py "$work" "$k"
chroot "$work" /usr/sbin/depmod "$k"
mksquashfs "$work" "$out/root.squashfs" -noappend -comp zstd -Xcompression-level "${ZLEVEL:-19}" -b 256K -quiet -no-progress
size=$(stat -c %s "$out/root.squashfs")
[ "$size" -le $((SLOT_MB << 20)) ] || { echo "システム領域に収まりません: $size" >&2; exit 1; }
du -sm "$work" | cut -f1 | xargs echo "展開後MB:"; ls -l "$out"
