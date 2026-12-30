#!/usr/bin/env python3
"""入っているDebianパッケージを、Debianのセキュリティ追跡データと照合する。
使い方: tests/cve.py <out/variant/packages.tsv> <追跡データのJSON>
データ: https://security-tracker.debian.org/tracker/data/json"""
import collections, json, subprocess, sys
pk = [l.rstrip('\n').split('\t') for l in open(sys.argv[1])]
src = {}
# 署名版は、元のソースの名前と版に読み替える(読み替えないと照合から漏れる)
def base(s, v):
    if s.startswith('linux-signed-'): return 'linux', v.replace('+', '-', 1)
    return s, v
for name, ver, s, sv in pk:
    s, sv = base(s, sv); src.setdefault((s, sv), []).append(name)
db = json.load(open(sys.argv[2])); lt = lambda a, b: subprocess.run(['dpkg', '--compare-versions', a, 'lt', b]).returncode == 0
fix, openv, missing = [], [], []
for (s, sv), names in sorted(src.items()):
    if s not in db: missing.append(s); continue
    for cve, d in db[s].items():
        r = d.get('releases', {}).get('trixie')
        if not r or not cve.startswith('CVE'): continue
        if r['status'] == 'resolved':
            f = r.get('fixed_version', '0')
            if f != '0' and lt(sv, f): fix.append((s, sv, cve, f, r.get('urgency')))
        elif r['status'] == 'open': openv.append((s, cve, r.get('urgency'), r.get('nodsa', '') or r.get('nodsa_reason', '')))
assert any(s in db for s, _ in src if s == 'linux'), 'カーネルが照合できていない'
print(f'ソースパッケージ {len(src)}件、追跡データに項目なし {len(missing)}件')
print(f'修正版があるのに古いもの: {len(fix)}件'); [print('  ', *x) for x in fix[:40]]
print(f'Debianがまだ直していないもの: {len(openv)}件')
wait = [x for x in openv if not x[3] and x[2] not in ('unimportant', 'low')]
for s, n in collections.Counter(x[0] for x in openv).most_common(15):
    print(f'   {s}: {n}件(うち、保留や軽微の判断がないもの {sum(x[0] == s for x in wait)}件)')
print('保留や軽微の判断がないもの:', ', '.join(f'{x[0]} {x[1]}' for x in wait[:60]))
sys.exit(bool(fix))
