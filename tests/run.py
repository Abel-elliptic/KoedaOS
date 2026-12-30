#!/usr/bin/env python3
"""dev版イメージの試験。使い方: tests/run.py <作業フォルダ> <試験名>...
先に build/rootfs.sh dev と build/image.sh dev を実行しておく。名前なしで一覧を表示する。"""
import json, os, shutil, subprocess, sys, tempfile, threading, time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, 'tests'))
from vm import VM
PIN, W, bad = 'koeda2026', '', []

def ok(name, cond, note=''):
    print(('OK  ' if cond else 'NG  ') + name + (f'  ({note})' if note != '' else ''), flush=True)
    if not cond: bad.append(name)

def usb(name):
    p = f'{W}/{name}.usb'; img = f'{ROOT}/out/dev/koedaos-1.0.0.img'
    subprocess.check_call(['cp', '--sparse=always', img, p]); subprocess.check_call(['truncate', '-s', '8G', p]); return p

def greeter(v):
    v.boot(); assert v.wait('pgrep koeda-ui', 90); time.sleep(8)

def setup(v, mode=468):
    """初期設定を画面操作で進める"""
    for y in (340, 340, mode): v.click(960, y); time.sleep(3)
    if mode == 468:
        v.type(PIN); v.key('tab'); v.type(PIN); v.key('ret')
    assert v.wait('systemctl is-active -q koeda-browser', 120)

def unlock(v):
    v.type(PIN + '\n'); assert v.wait('systemctl is-active -q koeda-browser', 90)

def t_firmware(fw):
    def run():
        v = VM(usb('fw-' + fw), W, name='fw-' + fw, fw=fw)
        try:
            s = v.boot(200); ok(f'起動 {fw}', v.wait('pgrep koeda-ui', 60), f'{s}秒(仮想)')
            if fw == 'secure': ok('Secure Bootが有効', v.sh('od -An -t u1 /sys/firmware/efi/efivars/SecureBoot-*')[1].split()[-1] == '1')
            if fw != 'bios': ok('UEFIのビット数', v.sh('cat /sys/firmware/efi/fw_platform_size')[1].strip() == ('32' if fw == 'uefi32' else '64'))
        finally: v.stop()
    return run

def t_update():
    d = tempfile.mkdtemp(dir=W); key = f'{d}/key'; srv = f'{d}/srv'
    subprocess.check_call(['openssl', 'genpkey', '-algorithm', 'ed25519', '-out', key], stderr=subprocess.DEVNULL)
    pub = subprocess.check_output(['openssl', 'pkey', '-in', key, '-pubout', '-outform', 'DER'])[-32:].hex()
    subprocess.check_call([f'{ROOT}/build/release.sh', 'sign', key, srv, 'dev'], env={**os.environ, 'RELEASE_VERSION': '1.0.1'})
    class H(SimpleHTTPRequestHandler):
        def __init__(s, *a): super().__init__(*a, directory=srv)
        def log_message(s, *a): pass
    h = ThreadingHTTPServer(('127.0.0.1', 0), H); threading.Thread(target=h.serve_forever, daemon=True).start()
    img = usb('update'); inject = f"echo {pub} > /usr/share/koeda/update.pub; echo http://10.0.2.2:{h.server_port} > /usr/share/koeda/update.url"
    slot = lambda v: v.sh('grep -o "koeda.slot=." /proc/cmdline')[1].strip()[-1]
    v = VM(img, W, name='update')
    try:
        greeter(v); setup(v); v.sh(inject); ok('最初はA側', slot(v) == 'a')
        m = open(f'{srv}/update.json').read(); open(f'{srv}/update.json', 'w').write(m.replace('1.0.1', '1.0.9'))
        r = v.ctl(cmd='update_check'); ok('改ざんした一覧を拒否', not r['ok'] and r['error'].startswith('bad_signature'), r.get('error'))
        open(f'{srv}/update.json', 'w').write(m)
        n = json.loads(m)['initrd']['name']; b = open(f'{srv}/{n}', 'rb').read(); open(f'{srv}/{n}', 'wb').write(b[:-1] + bytes([b[-1] ^ 1]))
        v.ctl(cmd='update_check'); r = v.ctl(200, cmd='update_apply')
        ok('改ざんした本体を拒否', not r['ok'] and r['error'].startswith('verify_failed'), r.get('error')); open(f'{srv}/{n}', 'wb').write(b)
        r = v.ctl(cmd='update_check'); ok('更新を検出', r['ok'] and '1.0.1' in json.dumps(r))
        r = v.ctl(200, cmd='update_apply'); ok('更新を書き込み', r['ok'], r.get('error', '')); v.sh('sync')
    finally: v.stop()
    v = VM(img, W, name='update')
    try: greeter(v); ok('次の起動はB側', slot(v) == 'b')  # 解錠せずに電源断 = 起動に失敗した想定
    finally: v.stop()
    v = VM(img, W, name='update')
    try:
        greeter(v); ok('失敗後はA側へ戻る', slot(v) == 'a'); unlock(v); v.sh(inject)
        v.ctl(cmd='update_check'); r = v.ctl(200, cmd='update_apply'); ok('再更新', r['ok'], r.get('error', '')); v.sh('sync')
    finally: v.stop()
    v = VM(img, W, name='update')
    try: greeter(v); unlock(v); time.sleep(5); ok('B側で利用開始', slot(v) == 'b'); v.sh('sync')
    finally: v.stop()
    v = VM(img, W, name='update')
    try: greeter(v); ok('以後もB側', slot(v) == 'b')
    finally: v.stop()
    h.shutdown()

def t_daily():
    img = usb('daily'); st = f'{W}/stick.img'
    subprocess.check_call(f'rm -f {st}; truncate -s 64M {st}; mkfs.vfat -n PHOTO {st} >/dev/null; echo hello > {W}/hello.txt; mcopy -i {st} {W}/hello.txt ::', shell=True)
    v = VM(img, W, name='daily')
    try:
        greeter(v); setup(v)
        ok('暗号化して保存', 'crypto_LUKS' in v.sh('lsblk -no FSTYPE')[1])
        v.cmd('blockdev-add', **{'driver': 'raw', 'node-name': 'st', 'file': {'driver': 'file', 'filename': st}}); v.cmd('device_add', driver='usb-storage', bus='x.0', drive='st', id='stick', removable=True)
        ok('USBメモリを自動で開く', v.wait('grep -rq hello /media/', 40)); mo = v.sh('grep /media/ /proc/mounts')[1]; ok('USB内の実行は禁止', all(o in mo for o in ('nosuid', 'nodev', 'noexec')))
        ok('ブラウザがUSBに書ける', v.sh('M=$(ls -d /media/*/ | head -1); P=$(systemctl show -p MainPID --value koeda-browser); nsenter -t $P -m setpriv --reuid=web --regid=web --init-groups touch "$M/w.txt"')[0] == 0)
        ok('安全な取り外し', v.ctl(cmd='usb_eject')['ok'] and v.sh('grep -q /media/ /proc/mounts')[0] == 1)
        v.cmd('device_del', id='stick'); time.sleep(4); v.cmd('device_add', driver='usb-storage', bus='x.0', drive='st', id='stick2', removable=True)
        ok('挿し直すとまた開く', v.wait('grep -rq hello /media/', 40)); v.cmd('device_del', id='stick2'); ok('いきなり抜いても残骸が残らない', v.wait('! grep -q /media/ /proc/mounts', 20))
        s = v.ctl(cmd='status')['data']['settings']; s.update(volume=33, timezone='Asia/Seoul', scale=125)
        ok('設定の変更', v.ctl(cmd='set_settings', settings=s)['ok']); ok('時刻帯の反映', 'KST' in v.sh('date')[1])
        ok('不正な設定を拒否', not v.ctl(cmd='set_settings', settings={**s, 'timezone': '../../etc/shadow'})['ok'])
        v.sh('su -s /bin/sh web -c "echo keep > /home/web/keep.txt"'); time.sleep(3)
        v.key('meta_l', 'l'); ok('画面ロック', v.wait('pgrep swaylock', 20)); time.sleep(4); v.shot('lock')
        v.type('badpin00\n'); time.sleep(6); ok('誤PINでは解除されない', v.sh('pgrep swaylock')[0] == 0)
        v.type(PIN + '\n'); ok('正PINで解除', v.wait('! pgrep swaylock', 40)); v.shot('unlocked')
        ok('一般ユーザーからの管理操作を拒否', '"ok":true' not in v.sh('''echo '{"cmd":"status"}' | su -s /bin/sh web -c koeda-ctl''')[1].replace(' ', ''))
        r = v.ctl(cmd='change_pin', old=PIN, new='newpin-77'); ok('PINの変更', r['ok'], r.get('error', ''))
        v.ctl(cmd='reboot'); v.p.wait(90); ok('正常に終了', v.p.returncode == 0)
    finally: v.stop()
    v = VM(img, W, name='daily')
    try:
        greeter(v); r = v.ctl(cmd='unlock', pin=PIN); ok('古いPINは無効', not r['ok'])
        t = [v.ctl(cmd='unlock', pin='x' * 8).get('error') for _ in range(7)]; ok('連続失敗で待たされる', any('wait' in (e or '') or 'many' in (e or '') for e in t), t[-1])
        time.sleep(65); v.type('newpin-77\n'); ok('新しいPINで解錠', v.wait('systemctl is-active -q koeda-browser', 90)); time.sleep(25); v.shot('again')
        ok('データが残る', v.sh('cat /home/web/keep.txt')[1].strip() == 'keep'); ok('設定が残る', v.ctl(cmd='status')['data']['settings']['volume'] == 33)
        ok('表示倍率が再起動後も効く', '1.25' in v.sh('E=$(tr "\\0" "\\n" < /proc/$(pgrep -o koeda-panel)/environ | grep -E "^(WAYLAND_DISPLAY|XDG_RUNTIME_DIR)=" | xargs); setpriv --reuid=koeda --regid=koeda --clear-groups env $E wlr-randr | grep Scale')[1])
        r = v.ctl(cmd='factory_reset', pin='wrong-pin'); ok('誤PINでは初期化しない', not r['ok'])
        time.sleep(3); r = v.ctl(cmd='factory_reset', pin='newpin-77'); ok('初期化', r['ok'], r.get('error', ''))
        try: v.p.wait(60)
        except subprocess.TimeoutExpired: pass
    finally: v.stop()
    v = VM(img, W, name='daily')
    try: greeter(v); ok('初期化後は最初の画面', v.ctl(cmd='status')['data']['phase'] == 'setup')
    finally: v.stop()

def t_security():
    v = VM(usb('sec'), W, name='sec')
    try:
        greeter(v); setup(v, 312); time.sleep(20)
        # ssは入れていないので/procから数える。0A=待ち受け。127.*と::1は外から届かない
        n, l = v.sh("cat /proc/net/tcp /proc/net/tcp6 | awk '$4==\"0A\"{print $2}'"); l = [a for a in l.split() if not a.split(':')[0].endswith(('7F', '01000000'))]
        ok('外向けの待ち受けなし', n == 0 and not l, ' '.join(l))
        ok('調べ方の確認(待ち受けを作ると見つかる)', ':0' in v.sh("(timeout 5 bash -c 'exec 3<>/dev/tcp/127.0.0.53/53' ) ; awk '$4==\"0A\"' /proc/net/tcp")[1])
        su = v.sh('find / -xdev -perm /6000 -type f 2>/dev/null')[1].split(); ok('特権つき実行ファイル', len(su) <= 3, ' '.join(su))
        print(v.sh('export SYSTEMD_COLORS=0; for u in koedad koeda-browser koeda-session; do systemd-analyze security $u --no-pager | tail -1; done; systemd-analyze security --no-pager | grep -v inactive | head -30; nft list ruleset')[1])
        p = '$(systemctl show -p MainPID --value koeda-browser)'
        ok('Chromiumのサンドボックス', '--no-sandbox' not in v.sh('ps -eo args')[1] and 'Seccomp:\t2' in v.sh("grep Seccomp: /proc/$(pgrep -f 'type=renderer' | head -1)/status")[1])
        ok('ブラウザから管理窓口が見えない', v.sh(f'nsenter -t {p} -m setpriv --reuid=web --regid=web --clear-groups sh -c "test -w /run/koeda/koedad.sock"')[0] != 0)
        ok('ブラウザから本体を書き換えられない', v.sh(f'nsenter -t {p} -m touch /usr/x /etc/x')[0] != 0)
        print(v.sh('systemctl --failed --no-legend; ls -l /run/koeda /run/koeda-web; sysctl kernel.kptr_restrict kernel.dmesg_restrict kernel.unprivileged_bpf_disabled kernel.yama.ptrace_scope')[1])
    finally: v.stop()

def t_measure():
    """仮想CPUの速さに左右されない値(読み込み量とメモリ)を測る"""
    v = VM(usb('measure'), W, name='measure')
    rd = lambda: int(v.sh("awk '{print $3}' /sys/block/sda/stat")[1]) // 2048
    mem = lambda: v.sh("awk '/MemAvailable|SwapTotal|SwapFree/{print $1,int($2/1024)}' /proc/meminfo | tr '\\n' ' '")[1]
    oom = lambda: v.sh("journalctl -k --no-pager | grep -c -i 'out of memory'")[1].strip()
    try:
        greeter(v); print('最初の画面まで: 読み込み', rd(), 'MB /', mem()); print(v.sh('systemd-analyze')[1])
        v.trust_test_ca(); setup(v); time.sleep(45); print('ブラウザ起動後: 読み込み', rd(), 'MB /', mem())
        v.sh('''P=$(systemctl show -p MainPID --value koeda-browser); nsenter -t $P -m setpriv --reuid=web --regid=web --init-groups true'''); v.key('ctrl', 't'); time.sleep(3)
        v.type('docs.google.com/spreadsheets/d/'); u = '1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms'; v.type(u); v.type('/edit\n')
        for i in range(4): time.sleep(20); print(f'シートを開いて{(i + 1) * 20}秒:', mem()); v.shot(f'sheet{i}')
        ok('メモリ不足の強制終了なし', oom() == '0')
        print(v.sh("ps -eo rss,comm --sort=-rss | awk '{a[$2]+=$1}END{for(k in a)print int(a[k]/1024),k}' | sort -rn | head -12")[1])
    finally: v.stop()

T = {**{f: t_firmware(f) for f in ('bios', 'uefi64', 'uefi32', 'secure')}, 'update': t_update, 'daily': t_daily, 'security': t_security, 'measure': t_measure}
if len(sys.argv) < 3: raise SystemExit(__doc__ + '\n試験名: ' + ' '.join(T))
W = os.path.abspath(sys.argv[1]); os.makedirs(W, exist_ok=True)
for n in sys.argv[2:]: print('##', n, flush=True); T[n]()
print('失敗: ' + ', '.join(bad) if bad else 'すべて成功'); sys.exit(bool(bad))
