// SPDX-License-Identifier: Apache-2.0
// Where Chromium has each element of the pages here: `node oracle.cjs shade ...`.
const { chromium } = require('playwright');
const fs = require('fs');
const LOOK = `<style>@font-face{font-family:T;src:url(/T.otf)}*{font-family:T!important}</style>
<script>addEventListener('load',()=>setTimeout(()=>{const go=(e,p)=>{const r=e.getBoundingClientRect();
console.log([p,e.localName,...[r.x+scrollX,r.y+scrollY,r.width,r.height].map(v=>Math.round(v*100)/100)].join(' '));
if(e.localName=='svg'||e.localName=='select')return;let n=0;for(const k of e.children)go(k,p+'.'+n++)};
go(document.body,'b');console.log('OVER')},700))</script>`;
(async () => {
  const browser = await chromium.launch();
  for (const name of process.argv.slice(2)) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    await page.route('**', route => {
      const font = route.request().url().endsWith('/T.otf');
      if (font) return route.fulfill({ body: fs.readFileSync(__dirname + '/../../../../assets/fonts/inter/Inter-Regular.otf'), headers: { 'access-control-allow-origin': '*' } });
      return route.fulfill({ contentType: 'text/html; charset=utf-8', body: fs.readFileSync(`${__dirname}/${name}.html`, 'utf8') + LOOK });
    });
    const said = [`# Where Chromium ${browser.version().split('.')[0]} has each element: its place, and x, y, width and height.`];
    const over = new Promise(done => page.on('console', m => m.text() === 'OVER' ? done() : said.push(m.text())));
    await page.goto('http://x.test/side');
    await over;
    fs.writeFileSync(`${__dirname}/${name}.txt`, said.join('\n') + '\n');
    await page.close();
  }
  await browser.close();
})();
