// メモリ上限(cgroup v1)付きで実ブラウザを起動し、表示の成否・時間・メモリを測る。
// root と Xvfb(DISPLAY) が必要。使い方: node run.mjs 出力.jsonl 回数 上限MB,.. ブラウザ,.. シナリオ,..
import puppeteer from 'puppeteer-core';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';

const [out, runs, limits, browsers, scenarios] = process.argv.slice(2);
const CG = `/sys/fs/cgroup/memory/browserbench-${process.pid}`;
const SHEET = 'https://docs.google.com/spreadsheets/d/1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms/edit';
const TIMEOUT = 30000;
const sleep = ms => new Promise(r => setTimeout(r, ms));
const read = f => fs.readFileSync(`${CG}/${f}`, 'utf8');
const stat = k => Number(read('memory.stat').match(new RegExp(`^${k} (\\d+)`, 'm'))[1]);
const mb = n => Math.round(n / 1048576);

// GASの一覧画面を模した3000行の表(本物のGASではない)
const rows = Array.from({ length: 3000 }, (_, i) =>
  `<tr>${Array.from({ length: 8 }, (_, c) => `<td>項目${i}-${c}</td>`).join('')}</tr>`).join('');
const server = http.createServer((_, res) => {
  res.setHeader('content-type', 'text/html; charset=utf-8');
  res.end(`<title>list</title><table>${rows}</table>`);
}).listen(0, '127.0.0.1');
await new Promise(r => server.on('listening', r));
const LIST = `http://127.0.0.1:${server.address().port}/`;

const CHROME = process.env.CHROME_BIN, FIREFOX = process.env.FIREFOX_BIN;
const chromeArgs = ['--no-sandbox', '--no-first-run', '--window-size=1280,720', '--lang=ja'];
const defs = {
  chrome: { browser: 'chrome', bin: CHROME, args: chromeArgs },
  'chrome-lowend': { browser: 'chrome', bin: CHROME, args: [...chromeArgs, '--enable-low-end-device-mode', '--renderer-process-limit=1'] },
  firefox: { browser: 'firefox', bin: FIREFOX, args: ['--width=1280', '--height=720'] },
};

async function openSheet(page) {
  const t = performance.now();
  await page.goto(SHEET, { waitUntil: 'domcontentloaded', timeout: TIMEOUT });
  // 表の描画領域に実サイズのcanvasが出るまで
  await page.waitForFunction(() => [...document.querySelectorAll('canvas')]
    .some(c => c.width > 300 && c.height > 200 && c.getBoundingClientRect().width > 300), { timeout: TIMEOUT });
  return Math.round(performance.now() - t);
}
async function openList(page) {
  const t = performance.now();
  await page.goto(LIST, { waitUntil: 'load', timeout: TIMEOUT });
  if (await page.$$eval('tr', r => r.length) !== 3000) throw new Error('list incomplete');
  return Math.round(performance.now() - t);
}

async function once(name, limit, scenario, run) {
  const d = defs[name];
  fs.mkdirSync(CG, { recursive: true });
  fs.writeFileSync(`${CG}/memory.limit_in_bytes`, `${limit}M`);
  if (mb(Number(read('memory.limit_in_bytes'))) !== limit) throw new Error('limit not applied');
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'bench-'));
  const wrap = path.join(profile, 'launch.sh');
  fs.writeFileSync(wrap, `#!/bin/sh\necho $$ > ${CG}/cgroup.procs\nexec "${d.bin}" "$@"\n`, { mode: 0o755 });
  const r = { browser: name, limitMB: limit, scenario, run, ok: false };
  const oom0 = Number(read('memory.oom_control').match(/oom_kill (\d+)/)?.[1] ?? 0);
  const fail0 = Number(read('memory.failcnt'));
  let peak = 0, b;
  const timer = setInterval(() => { peak = Math.max(peak, stat('total_rss') + stat('total_shmem')); }, 50);
  const work = (async () => {
    const t = performance.now();
    b = await puppeteer.launch({ browser: d.browser, executablePath: wrap, args: d.args, headless: false,
      userDataDir: path.join(profile, 'p'), defaultViewport: null, timeout: TIMEOUT, protocolTimeout: TIMEOUT });
    r.launchMs = Math.round(performance.now() - t);
    const page = (await b.pages())[0] ?? await b.newPage();
    if (scenario === 'blank') await sleep(1000);
    if (scenario === 'list') r.listMs = await openList(page);
    if (scenario === 'sheet' || scenario === 'both') r.sheetMs = await openSheet(page);
    if (scenario === 'both') r.listMs = await openList(await b.newPage());
    await sleep(3000); // 表示後に落ちないかと、落ち着いた後の使用量を見る
    if (scenario !== 'blank') await page.evaluate(() => document.title); // まだ応答するか
    r.settledMB = mb(stat('total_rss') + stat('total_shmem'));
    if (process.env.SHOT && run === 1) await page.screenshot({ path: `${process.env.SHOT}/${name}-${limit}-${scenario}.png` });
    r.ok = true;
  })();
  try {
    await Promise.race([work, sleep(75000).then(() => { throw new Error('overall timeout'); })]);
  } catch (e) { r.error = String(e.message).split('\n')[0].slice(0, 160); }
  work.catch(() => {});
  clearInterval(timer);
  r.peakMB = mb(peak);
  r.oomKills = Number(read('memory.oom_control').match(/oom_kill (\d+)/)?.[1] ?? 0) - oom0;
  r.limitHits = Number(read('memory.failcnt')) - fail0;
  if (r.oomKills) r.ok = false;
  await Promise.race([b?.close().catch(() => {}), sleep(5000)]);
  // このcgroup内(=自分が起動したもの)だけを終了
  for (let i = 0; i < 20; i++) {
    const pids = read('cgroup.procs').trim().split('\n').filter(Boolean);
    if (!pids.length) break;
    for (const p of pids) try { process.kill(Number(p), 'SIGKILL'); } catch {}
    await sleep(200);
  }
  fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
  fs.writeFileSync(`${CG}/memory.force_empty`, '0');
  fs.appendFileSync(out, JSON.stringify(r) + '\n');
  console.log(JSON.stringify(r));
}

for (const l of limits.split(',')) for (const n of browsers.split(',')) for (const s of scenarios.split(','))
  for (let i = 1; i <= Number(runs); i++) await once(n, Number(l), s, i);
fs.rmdirSync(CG);
server.close();
process.exit(0);
