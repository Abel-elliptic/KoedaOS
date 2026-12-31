// 宣伝画像を作る。使い方: node branding/promo.cjs <使用中の画面.png> <設定の画面.png> <出力先>
const {chromium}=require('playwright'),fs=require('fs'),path=require('path');const [a,b,out]=process.argv.slice(2).map(p=>path.resolve(p));
(async()=>{const d=__dirname,f=d+'/.promo.tmp.html';fs.writeFileSync(f,fs.readFileSync(d+'/promo.html','utf8').replace('SHOT1','file://'+a).replace('SHOT2','file://'+b));
const br=await chromium.launch(),p=await br.newPage({viewport:{width:1600,height:900},deviceScaleFactor:1.5});await p.goto('file://'+f);await p.evaluate(()=>document.fonts.ready);await p.waitForTimeout(500);
for(const n of ['wide','square','feature'])await p.locator('#'+n).screenshot({path:`${out}/${n}.png`});await br.close();fs.unlinkSync(f)})()
