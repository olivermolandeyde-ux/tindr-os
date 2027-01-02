// SPDX-License-Identifier: Apache-2.0
// Makes `want.txt`: where a grown browser puts all the boxes of each line of `cases.txt`.
// Run: node oracle.cjs
const { chromium } = require('playwright'), fs = require('fs'), path = require('path');
const here = name => path.join(__dirname, name);
(async () => {
  const b = await chromium.launch(), p = await b.newPage({ viewport: { width: 1280, height: 800 } });
  const cases = fs.readFileSync(here('cases.txt'), 'utf8').trimEnd().split('\n').map((c, n) => `<div class=c id=c${n}>${c}</div>`).join('\n');
  const page = fs.readFileSync(here('page.html'), 'utf8').replace('CASES', () => cases), font = fs.readFileSync(here('../../../../assets/fonts/inter/Inter-Regular.otf'));
  await p.route('**/*', r => r.fulfill(r.request().url().endsWith('/a') ? { contentType: 'text/html; charset=utf-8', body: page } : r.request().url().endsWith('.otf') ? { body: font } : { status: 404, body: '' }));
  const out = []; let done; const all = new Promise(r => done = r);
  p.on('console', m => m.text() === 'OVER' ? done() : m.type() === 'log' && out.push(m.text()));
  await p.goto('http://x.test/a'); await all;
  fs.writeFileSync(here('want.txt'), out.join('\n') + '\n'); await b.close();
})();
