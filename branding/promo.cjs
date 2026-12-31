// 宣伝画像を作る。使い方: node branding/promo.cjs <promo.html|instagram.html> <使用中の画面.png> <設定の画面.png> <出力先>
const {chromium}=require('playwright'),fs=require('fs'),path=require('path');const [a,b,out]=process.argv.slice(3).map(p=>path.resolve(p)),src=process.argv[2];
(async()=>{const d=__dirname,f=d+'/.promo.tmp.html';fs.writeFileSync(f,fs.readFileSync(d+'/'+src,'utf8').replace('SHOT1','file://'+a).replace('SHOT2','file://'+b));
const br=await chromium.launch(),p=await br.newPage({viewport:{width:1600,height:1350},deviceScaleFactor:src=='instagram.html'?1:1.5});await p.goto('file://'+f);await p.evaluate(()=>document.fonts.ready);await p.waitForTimeout(500);
for(const n of await p.evaluate(()=>[...document.querySelectorAll('section')].map(e=>e.id)))await p.locator('#'+n).screenshot({path:`${out}/${n}.png`});await br.close();fs.unlinkSync(f)})()
