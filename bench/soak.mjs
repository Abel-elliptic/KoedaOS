// KoedaOSに入れるChromiumそのものをエミュレーションなしで動かし、シートを開いたまま落ちないかを繰り返し確かめる。
// 使い方: CHROME_BIN=... node soak.mjs 並列数 回数 秒数 [追加の引数...]
import puppeteer from 'puppeteer-core';
import fs from 'node:fs';
const [par, runs, secs, ...extra] = process.argv.slice(2);
const SHEET = 'https://docs.google.com/spreadsheets/d/1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms/edit';
const sleep = ms => new Promise(r => setTimeout(r, ms));
let ok = 0, crash = 0, fail = 0;
async function one() {
  const dir = fs.mkdtempSync('/tmp/soak-');
  const b = await puppeteer.launch({ executablePath: process.env.CHROME_BIN, headless: false, userDataDir: dir,
    args: ['--no-sandbox', '--no-first-run', '--window-size=1280,720', '--lang=ja', ...extra] });
  try {
    const p = await b.newPage(); let dead = null;
    p.on('error', e => { dead = e.message; });
    await p.goto(SHEET, { waitUntil: 'domcontentloaded', timeout: 60000 });
    await p.waitForFunction(() => [...document.querySelectorAll('canvas')].some(c => c.width > 300 && c.height > 200), { timeout: 60000 });
    for (let i = 0; i < Number(secs) && !dead; i++) {
      if (i % 5 === 0) await p.mouse.wheel({ deltaY: i % 10 ? 400 : -400 }).catch(() => {});
      await sleep(1000);
    }
    if (dead) { crash++; console.log('落ちた:', dead); } else ok++;
  } catch (e) { fail++; console.log('失敗:', String(e.message).slice(0, 160)); }
  finally { await b.close().catch(() => {}); fs.rmSync(dir, { recursive: true, force: true }); }
}
let left = Number(runs);
await Promise.all(Array.from({ length: Number(par) }, async () => { while (left-- > 0) await one(); }));
console.log(`${extra.join(' ') || '既定'}: 成功${ok} 異常終了${crash} 失敗${fail}`);
