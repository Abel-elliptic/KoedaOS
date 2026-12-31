#!/usr/bin/env python3
"""削りすぎの検査。カーネル部品と実行ファイルが必要とするものが、すべて残っているかを確かめる。
使い方: build/check.py <展開したシステム> <カーネルの版>"""
import os, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
root, k = sys.argv[1:]; mod = f'{root}/usr/lib/modules/{k}'
name = lambda p: re.sub(r'\.ko(\.xz)?$', '', os.path.basename(p)).replace('-', '_')
have = {name(os.path.join(d, f)): os.path.join(d, f) for d, _, fs in os.walk(mod + '/kernel') for f in fs if '.ko' in f}
builtin = {name(l.strip()) for l in open(mod + '/modules.builtin')}
files = list(have.values()); bad = []
out = subprocess.run(['chroot', root, '/usr/sbin/modinfo', '-F', 'depends'] + [f[len(root):] for f in files], capture_output=True, text=True, check=True).stdout.splitlines()
assert len(out) == len(files)
deps = {name(p): [d.replace('-', '_') for d in l.split(',') if d] for p, l in zip(files, out)}
# 必要な相手を失った部品は、残しても読み込めないので取り除く
gone = 0
while lost := [m for m in have if any(d not in have and d not in builtin for d in deps[m])]:
    for m in lost: os.unlink(have.pop(m)); gone += 1
# 起動と利用に欠かせない部品
for m in 'squashfs overlay dm_crypt ext4 vfat exfat ntfs3 usb_storage uas sd_mod nvme mmc_block sdhci_acpi sdhci_pci ahci i915 usbhid hid_multitouch btusb iwlwifi iwlmvm rtw88_pci rtl8xxxu r8723bs hci_uart brcmfmac ath10k_pci mt76x2u r8169 e1000e r8152 snd_hda_intel snd_usb_audio snd_intel_sst_acpi nf_tables nft_ct virtio_gpu zram xhci_pci'.split():
    if m not in have and m not in builtin: bad.append(f'必須の {m} がない')
libs = {f for t in ('usr/lib/x86_64-linux-gnu', 'usr/lib/systemd', 'usr/lib/chromium') for _, _, fs in os.walk(f'{root}/{t}') for f in fs if '.so' in f}
def needs(p):
    if os.path.islink(p) or open(p, 'rb').read(4) != b'\x7fELF': return []
    r = subprocess.run(['readelf', '-d', p], capture_output=True, text=True).stdout
    return [f'{p[len(root):]} に {n} がない' for n in re.findall(r'\(NEEDED\).*\[(.+)\]', r) if n not in libs and not n.startswith('ld-linux')]
elf = [os.path.join(d, f) for t in ('usr/bin', 'usr/sbin', 'usr/libexec', 'usr/lib/systemd', 'usr/lib/x86_64-linux-gnu', 'usr/lib/chromium') for d, _, fs in os.walk(f'{root}/{t}') for f in fs]
with ThreadPoolExecutor(8) as ex: missing = [m for r in ex.map(needs, elf) for m in r]
bad += missing
print(f'カーネル部品{len(have)}個(依存切れ{gone}個を除去)、実行ファイル等{len(elf)}個を確認'); print('\n'.join(bad)); sys.exit(bool(bad))
