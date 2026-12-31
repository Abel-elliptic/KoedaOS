#!/usr/bin/env python3
"""QEMUでイメージを起動し、画面の撮影・キー入力・シリアル経由の確認を行う部品。"""
import json, os, re, socket, subprocess, sys, time

class VM:
    def __init__(self, img, work, mem=1024, fw='uefi64', disks=(), usb=True, name='vm', gpu='virtio-vga', extra=()):
        self.w = os.path.join(work, name); os.makedirs(self.w, exist_ok=True)
        self.ser, self.qmp = f'{self.w}/ser', f'{self.w}/qmp'
        for p in (self.ser, self.qmp):
            if os.path.exists(p): os.unlink(p)
        a = ['qemu-system-x86_64', '-accel', os.environ.get('KOEDA_ACCEL', 'tcg,thread=multi'), '-cpu', 'max', '-smp', '3', '-m', str(mem),
             '-device', gpu + ',xres=1280,yres=720', '-display', 'none', '-audiodev', 'none,id=a',
             '-device', 'intel-hda', '-device', 'hda-output,audiodev=a',
             '-device', 'qemu-xhci,id=x', '-device', 'usb-tablet,bus=x.0', '-device', 'usb-kbd,bus=x.0',
             '-nic', 'user,model=virtio-net-pci', '-serial', f'unix:{self.ser},server,nowait',
             '-qmp', f'unix:{self.qmp},server,nowait', '-no-reboot']
        if fw != 'bios':
            sfx, bits = {'uefi64': ('_4M', ''), 'uefi32': ('_4M', '32'), 'secure': ('_4M.ms', '')}[fw]
            code = f'/usr/share/OVMF/OVMF{bits}_CODE{sfx}.fd'
            vars_ = f'/usr/share/OVMF/OVMF{bits}_VARS{sfx}.fd'
            subprocess.check_call(['cp', vars_, f'{self.w}/vars.fd'])
            a += ['-machine', 'q35,smm=on', '-global', 'driver=cfi.pflash01,property=secure,value=on',
                  '-drive', f'if=pflash,format=raw,readonly=on,file={code}', '-drive', f'if=pflash,format=raw,file={self.w}/vars.fd']
        if img:
            a += ['-drive', f'if=none,id=boot,format=raw,file={img},cache=unsafe']
            a += ['-device', 'usb-storage,bus=x.0,drive=boot,removable=on,bootindex=1'] if usb else ['-device', 'virtio-blk-pci,drive=boot,bootindex=1']
        for i, d in enumerate(disks):
            a += ['-drive', f'if=none,id=d{i},format=raw,file={d},cache=unsafe', '-device', f'virtio-blk-pci,drive=d{i},bootindex={i + 2}']
        self.t0 = time.time()
        self.p = subprocess.Popen(a + list(extra), stderr=open(f'{self.w}/qemu.log', 'w'))
        self.s, self.q = self._conn(self.ser), self._conn(self.qmp)
        self.s.settimeout(1); self.q.settimeout(30); self.qf = self.q.makefile('r'); self.qf.readline()
        self.cmd('qmp_capabilities'); self.log = ''

    def _conn(self, p):
        for _ in range(100):
            try:
                s = socket.socket(socket.AF_UNIX); s.connect(p); return s
            except OSError: time.sleep(.1)
        raise SystemExit(open(f'{self.w}/qemu.log').read())

    def cmd(self, c, **a):
        self.q.sendall(json.dumps({'execute': c, 'arguments': a}).encode() + b'\n')
        while True:
            r = json.loads(self.qf.readline())
            if 'return' in r: return r['return']
            if 'error' in r: raise RuntimeError(r['error'])

    def shot(self, name):
        ppm = f'{self.w}/{name}.ppm'; self.cmd('screendump', filename=ppm)
        subprocess.check_call(['convert', ppm, f'{self.w}/{name}.png']); os.unlink(ppm); return f'{self.w}/{name}.png'

    def key(self, *k, hold=100):
        self.cmd('send-key', keys=[{'type': 'qcode', 'data': x} for x in k], **{'hold-time': hold}); time.sleep(hold / 1000 + .05)

    def type(self, s):
        m = {' ': 'spc', '\n': 'ret', '-': 'minus', '.': 'dot', '/': 'slash', '\t': 'tab'}
        for c in s: self.key(*(['shift', c.lower()] if c.isupper() else [m.get(c, c)]))

    def click(self, x, y, w=1280, h=720):
        ev = lambda **k: self.cmd('input-send-event', events=[k])
        for ax, v, n in (('x', x, w), ('y', y, h)): ev(type='abs', data={'axis': ax, 'value': int(v * 32767 / n)})
        time.sleep(.3)
        for d in (True, False): ev(type='btn', data={'down': d, 'button': 'left'}); time.sleep(.15)

    def sh(self, c, t=60):
        """試験用の管理シェルで実行(dev版のみ)"""
        n = f'E{int(time.time() * 1000) % 10**9}'
        self.s.sendall(f'{c}; echo {n}_$?_\n'.encode()); buf, end = '', time.time() + t
        while time.time() < end:
            try: buf += self.s.recv(65536).decode('utf8', 'replace')
            except socket.timeout: continue
            m = re.search(n + r'_(\d+)_', buf)
            if m:
                body = buf[:m.start()]; i = body.find('_$?_'); return int(m[1]), (body[i + 4:] if i >= 0 else body).replace('\r', '').strip()
        raise TimeoutError(c + ' :: ' + buf[-500:])

    def boot(self, t=300):
        end = time.time() + t
        while time.time() < end:
            try:
                if self.sh('echo up', 5)[1].endswith('up'):
                    self.sh("PS1=; stty -echo; stty cols 300"); self.sh('true')
                    return round(time.time() - self.t0)
            except TimeoutError: pass
        # 後から調べられるよう、止まった瞬間のメモリを残す
        self.shot('noboot'); self.cmd('stop'); self.q.settimeout(120)
        self.cmd('pmemsave', val=0, size=1 << 30, filename=f'{self.w}/noboot.mem'); raise TimeoutError('boot')

    def wait(self, c, t=180):
        end = time.time() + t
        while time.time() < end:
            if self.sh(c)[0] == 0: return True
            time.sleep(2)
        return False

    def stop(self):
        if self.p.poll() is None:
            self.p.terminate(); self.p.wait(20)

    def ctl(self, _t=300, **req):
        """koedadへ直接頼む(dev版のみ)"""
        r = self.sh("echo '" + json.dumps(req, ensure_ascii=False) + "' | koeda-ctl", _t)[1]
        return json.loads(r[r.index('{'):])

    def trust_test_ca(self):
        """通信を検査する作業環境では、その証明書を試験中だけ信頼させる"""
        import base64
        p = '/root/.ccr/agent-proxy-ca.crt'
        if not os.path.exists(p): return
        der = base64.b64encode(subprocess.check_output(['openssl', 'x509', '-in', p, '-outform', 'DER'])).decode()
        body = json.dumps({'CACertificates': [der]}); self.sh('mkdir -p /etc/chromium/policies/managed; : > /tmp/p')
        for i in range(0, len(body), 200): self.sh(f"printf %s '{body[i:i + 200]}' >> /tmp/p")
        self.sh('install -m644 /tmp/p /etc/chromium/policies/managed/test-ca.json')
        port = re.search(r':(\d+)/?$', os.environ.get('HTTPS_PROXY', ''))
        if port: self.sh(f"echo '--proxy-server=http://10.0.2.2:{port[1]}' > /etc/koeda-browser.extra")
