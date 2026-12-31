#!/usr/bin/env python3
"""dev版イメージの試験。使い方: tests/run.py <作業フォルダ> <試験名>...
先に build/rootfs.sh dev と build/image.sh dev を実行しておく。名前なしで一覧を表示する。"""
import json, os, shutil, subprocess, sys, tempfile, threading, time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
VERSION = next(l.split('=')[1].strip() for l in open(f'{ROOT}/build/config') if l.startswith('VERSION='))
sys.path.insert(0, os.path.join(ROOT, 'tests'))
from vm import VM
PIN, W, bad = 'koeda2026', '', []

def ok(name, cond, note=''):
    print(('OK  ' if cond else 'NG  ') + name + (f'  ({note})' if note != '' else ''), flush=True)
    if not cond: bad.append(name)

def usb(name):
    p = f'{W}/{name}.usb'; img = f'{ROOT}/out/dev/koedaos-{VERSION}.img'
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
    # KOEDA_KEYに本物の秘密鍵を指定すると、OSに入っている公開鍵のまま試す
    real = os.environ.get('KOEDA_KEY')
    if real: key = real
    else: subprocess.check_call(['openssl', 'genpkey', '-algorithm', 'ed25519', '-out', key], stderr=subprocess.DEVNULL)
    pub = subprocess.check_output(['openssl', 'pkey', '-in', key, '-pubout', '-outform', 'DER'])[-32:].hex()
    subprocess.check_call([f'{ROOT}/build/release.sh', 'sign', key, srv, 'dev'], env={**os.environ, 'RELEASE_VERSION': '9.0.1'})
    class H(SimpleHTTPRequestHandler):
        def __init__(s, *a): super().__init__(*a, directory=srv)
        def log_message(s, *a): pass
    h = ThreadingHTTPServer(('127.0.0.1', 0), H); threading.Thread(target=h.serve_forever, daemon=True).start()
    img = usb('update'); inject = ('' if real else f'echo {pub} > /usr/share/koeda/update.pub; ') + f"echo http://10.0.2.2:{h.server_port} > /usr/share/koeda/update.url"
    slot = lambda v: v.sh('grep -o "koeda.slot=." /proc/cmdline')[1].strip()[-1]
    v = VM(img, W, name='update')
    try:
        greeter(v); setup(v); v.sh(inject); ok('最初はA側', slot(v) == 'a')
        m = open(f'{srv}/update.json').read(); open(f'{srv}/update.json', 'w').write(m.replace('9.0.1', '9.0.9'))
        r = v.ctl(cmd='update_check'); ok('改ざんした一覧を拒否', not r['ok'] and r['error'].startswith('bad_signature'), r.get('error'))
        open(f'{srv}/update.json', 'w').write(m)
        n = json.loads(m)['initrd']['name']; b = open(f'{srv}/{n}', 'rb').read(); open(f'{srv}/{n}', 'wb').write(b[:-1] + bytes([b[-1] ^ 1]))
        v.ctl(cmd='update_check'); r = v.ctl(200, cmd='update_apply')
        ok('改ざんした本体を拒否', not r['ok'] and r['error'].startswith('verify_failed'), r.get('error')); open(f'{srv}/{n}', 'wb').write(b)
        r = v.ctl(cmd='update_check'); ok('更新を検出', r['ok'] and '9.0.1' in json.dumps(r))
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
        v.type('badpin00\n'); time.sleep(20); ok('誤PINでは解除されない', v.sh('pgrep swaylock')[0] == 0)
        v.type(PIN + '\n'); ok('正PINで解除', v.wait('! pgrep swaylock', 40) and (time.sleep(4) or lit(v, 'unlocked')))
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
        # 実物の部品はVMにないので、ドライバーの読み込みと、部品の番号・制御用ファイルの対応だけを確かめる
        n, l = v.sh('modprobe r8723bs && modprobe hci_uart && grep -q ^r8723bs /proc/modules && ls /usr/lib/firmware/rtlwifi/rtl8723bs_nic.bin /usr/lib/firmware/rtl_bt/rtl8723bs_fw.bin && modprobe -R sdio:c07v024CdB723')
        ok('スティックPC用Wi-Fi(RTL8723BS)のドライバー', n == 0 and l.strip().endswith('r8723bs'), l.strip().split('\n')[-1])
        su = v.sh('find / -xdev -perm /6000 -type f 2>/dev/null')[1].split(); ok('特権つき実行ファイル', len(su) <= 3, ' '.join(su))
        print(v.sh('export SYSTEMD_COLORS=0; for u in koedad koeda-browser koeda-session; do systemd-analyze security $u --no-pager | tail -1; done; systemd-analyze security --no-pager | grep -v inactive | head -30; nft list ruleset')[1])
        p = '$(systemctl show -p MainPID --value koeda-browser)'
        ok('Chromiumのサンドボックス', '--no-sandbox' not in v.sh('ps -eo args')[1] and 'Seccomp:\t2' in v.sh("grep Seccomp: /proc/$(pgrep -f 'type=renderer' | head -1)/status")[1])
        ok('ブラウザから管理窓口が見えない', v.sh(f'nsenter -t {p} -m setpriv --reuid=web --regid=web --clear-groups sh -c "test -w /run/koeda/koedad.sock"')[0] != 0)
        ok('ブラウザから本体を書き換えられない', v.sh(f'nsenter -t {p} -m touch /usr/x /etc/x')[0] != 0)
        print(v.sh('systemctl --failed --no-legend; ls -l /run/koeda /run/koeda-web; sysctl kernel.kptr_restrict kernel.dmesg_restrict kernel.unprivileged_bpf_disabled kernel.yama.ptrace_scope')[1])
    finally: v.stop()

def lit(v, name):
    """内部の応答ではなく、実際に映っている画面の明るさで判断する"""
    return float(subprocess.check_output(['identify', '-format', '%[fx:mean]', v.shot(name)])) > .05

def t_hours(fw='bios'):
    """起動時間。時計を進めて、消灯・ロック・自動復帰・起きる予約を確かめる"""
    n = 'hours-' + fw; v = VM(usb(n), W, name=n, fw=fw, gpu='VGA')  # virtioの画面装置はスリープから復帰しない
    env = 'E=$(tr "\\0" "\\n" < /proc/$(pgrep -o koeda-panel)/environ | grep -E "^(WAYLAND_DISPLAY|XDG_RUNTIME_DIR)=" | xargs); setpriv --reuid=koeda --regid=koeda --clear-groups env $E '
    clock = lambda t: v.sh(f'date -s "{t}"')
    screen = lambda: v.sh(env + 'wlopm')[1]
    idle = lambda: v.sh("tr '\\0' ' ' < /proc/$(pgrep -o swayidle)/cmdline")[1]
    locked = lambda: v.sh('pgrep swaylock')[0] == 0
    alarm = lambda: int(v.sh('echo $(( $(cat /sys/class/rtc/rtc0/wakealarm) - $(cat /sys/class/rtc/rtc0/since_epoch) + $(date +%s) ))')[1])
    epoch = lambda t: int(v.sh(f'date -d "{t}" +%s')[1])
    try:
        greeter(v); setup(v); time.sleep(8); v.sh('systemctl stop systemd-timesyncd')
        st = v.ctl(cmd='status')['data']; s = st['settings']; ok('起きる予約に対応', st['wakes'])
        s['schedule'].update(weeks=[31] * 5 + [8, 0], skip_holidays=True, breaks=[{'from': 1231, 'to': 103}], start=1020, end=480); ok('逆の時間を拒否', not v.ctl(cmd='set_settings', settings=s)['ok'])
        s['schedule'].update(start=480, end=1020, enabled=True)
        clock('2026-12-30 16:59:00'); ok('設定', v.ctl(cmd='set_settings', settings=s)['ok']); time.sleep(8)
        ok('起動時間内は消灯もロックもしない', 'timeout' not in idle(), idle())
        clock('2026-12-30 17:00:05'); time.sleep(8); ok('起動時間後は片付けを待つ', 'timeout 300 /usr/bin/koeda-panel close' in idle())
        v.sh(env + 'koeda-panel close'); time.sleep(3); ok('ロックして消灯', locked() and 'off' in screen() and not lit(v, 'closed'))
        time.sleep(60); a = alarm() - int(v.sh('date +%s')[1]); w = epoch('2027-01-04 08:00') - int(v.sh('date +%s')[1]); ok('起きる予約(先すぎる場合は23時間以内の中継ぎ)', abs(a - w) < 5 or 74000 < a <= 82800, f'{a}秒後/開始まで{w}秒')
        for t in ('2026-12-31 09:00', '2027-01-02 09:00', '2027-01-03 09:00'): clock(t); time.sleep(7); ok(f'{t}は開かない', locked() and 'off' in screen())
        clock('2027-01-04 07:59:55'); time.sleep(14); ok('1月4日8時に自動で表示', not locked() and lit(v, 'open'))
        clock('2027-01-23 09:00'); time.sleep(7); ok('第4土曜は開く', 'timeout' not in idle())
        clock('2027-01-16 09:00'); time.sleep(7); ok('第3土曜は開かない', 'timeout' in idle())
        clock('2027-01-11 07:59:55'); time.sleep(12); ok('祝日(成人の日)は開かない', 'timeout' in idle())
        v.sh(env + 'koeda-panel lock'); clock('2027-01-12 07:59:55'); time.sleep(14); ok('手動のロックは自動で開けない', locked() and lit(v, 'manual'))
        v.sh('pkill -9 swaylock'); time.sleep(6); ok('ロック画面が落ちても掛け直す', locked() and lit(v, 'relock'))
        v.type(PIN + '\n'); time.sleep(12); ok('PINでは開く', not locked() and lit(v, 'pin'))
        s['schedule']['after'] = 'sleep'; v.sh('echo 60 > /etc/koeda-wake-step'); clock('2027-01-13 07:55:30'); v.ctl(cmd='set_settings', settings=s); time.sleep(8)
        t0 = time.time(); v.s.sendall((env + 'koeda-panel close &\n').encode())
        # QEMUはS3だけが時計で起きる。中継ぎの60秒ごとに起きては眠り直すのを、外から数える
        run, sleeps = True, 0
        while time.time() - t0 < 420:
            now = v.cmd('query-status')['status'] == 'running'
            if run and not now: sleeps += 1; last = time.time()
            if now and not run: last = time.time()
            run = now
            if sleeps and run and time.time() - last > 45: break
            time.sleep(1)
        ok('スリープし、途中で起きても開始まで眠り直す', sleeps >= 3, f'{sleeps}回')
        ok('予約した時刻に起きる', v.sh('test $(date +%H%M) -ge 0757 -a $(date +%H%M) -le 0803')[0] == 0, v.sh('date')[1])
        ok('起きたら自動で表示', v.wait('test $(date +%H) -ge 8', 150) and (time.sleep(10) or not locked()) and lit(v, 'woke'))
        v.key('meta_l', 'i'); time.sleep(6); v.shot('settings')
    finally: v.stop()

def t_measure():
    """仮想CPUの速さに左右されない値(読み込み量とメモリ)を測る"""
    v = VM(usb('measure'), W, name='measure')
    rd = lambda: int(v.sh("awk '{print $3}' /sys/block/sda/stat")[1]) // 2048
    mem = lambda: v.sh("awk '/MemAvailable|SwapTotal|SwapFree/{print $1,int($2/1024)}' /proc/meminfo | tr '\\n' ' '")[1]
    oom = lambda: v.sh("journalctl -k --no-pager | grep -c -i 'out of memory'")[1].strip()
    try:
        greeter(v); v.sh('sysctl -w kernel.print-fatal-signals=1'); print('最初の画面まで: 読み込み', rd(), 'MB /', mem()); print(v.sh('systemd-analyze')[1])
        v.trust_test_ca(); setup(v); time.sleep(45); print('ブラウザ起動後: 読み込み', rd(), 'MB /', mem())
        v.sh('''P=$(systemctl show -p MainPID --value koeda-browser); nsenter -t $P -m setpriv --reuid=web --regid=web --init-groups true'''); v.key('ctrl', 't'); time.sleep(3)
        v.type('docs.google.com/spreadsheets/d/'); u = '1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms'; [(v.type(c), time.sleep(.15)) for c in u]; v.type('/edit\n')  # 速いとShiftを取りこぼす
        for i in range(4): time.sleep(20); print(f'シートを開いて{(i + 1) * 20}秒:', mem()); v.shot(f'sheet{i}')
        ok('本当にシートが開いた', v.sh("find /home/web -name 'History*' -exec grep -aqi 'Example Spreadsheet' {} \\; -print | grep -q .")[0] == 0)
        ok('メモリ不足の強制終了なし', oom() == '0')
        ok('ブラウザの異常終了なし', v.sh("journalctl -k --no-pager | grep -E 'segfault|fatal signal|traps:'")[0] != 0)
        print(v.sh("ps -eo rss,comm --sort=-rss | awk '{a[$2]+=$1}END{for(k in a)print int(a[k]/1024),k}' | sort -rn | head -12")[1])
    finally: v.stop()

def t_tabs():
    """同じシートをn枚いっぺんに開き、残りメモリと強制終了の有無を見る"""
    v = VM(usb('tabs'), W, name='tabs')
    try:
        greeter(v); v.trust_test_ca()
        log = lambda: v.sh("journalctl -b --no-pager | grep -E -i 'out of memory|segfault|fatal signal' | wc -l")[1].strip()
        u = 'https://docs.google.com/spreadsheets/d/1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms/edit'
        v.sh('cp /etc/koeda-browser.extra /run/extra'); setup(v); time.sleep(20)
        for n in (1, 3, 5, 8):
            v.sh('systemctl stop koeda-browser; rm -rf /home/web/.config/chromium/Default/Session*; '
                 f'(cat /run/extra; for i in $(seq {n}); do echo "{u}#$i"; done) > /etc/koeda-browser.extra; systemctl start koeda-browser')
            time.sleep(60 + 12 * n)
            print(f'シート{n}枚:', v.sh("awk '/MemAvailable|SwapFree|SwapTotal/{print $1,int($2/1024)}' /proc/meminfo | tr '\\n' ' '; echo -n ' render='; pgrep -fc 'type=renderer'; head -n1 /proc/pressure/memory")[1].replace('\n', ' '), log(), flush=True)
            v.shot(f'n{n}'); v.key('ctrl', '1', hold=500); time.sleep(12); v.shot(f'n{n}back')  # 枚数と中身は目で確かめる
        ok('強制終了なし', log() == '0')
    finally: v.stop()

T = {**{f: t_firmware(f) for f in ('bios', 'uefi64', 'uefi32', 'secure')}, 'update': t_update, 'daily': t_daily, 'security': t_security, 'measure': t_measure, 'tabs': t_tabs, 'hours': t_hours, 'hours-secure': lambda: t_hours('secure')}
if len(sys.argv) < 3: raise SystemExit(__doc__ + '\n試験名: ' + ' '.join(T))
W = os.path.abspath(sys.argv[1]); os.makedirs(W, exist_ok=True)
for n in sys.argv[2:]: print('##', n, flush=True); T[n]()
print('失敗: ' + ', '.join(bad) if bad else 'すべて成功'); sys.exit(bool(bad))
