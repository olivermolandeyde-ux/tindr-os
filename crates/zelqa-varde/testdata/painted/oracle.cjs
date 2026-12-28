// SPDX-License-Identifier: Apache-2.0
// How Chromium paints the pages here: `node oracle.cjs lines ...`. Each row of the picture
// is a line of `colour*count`, and `=n` stands for n more rows like the one before.
const { chromium } = require('playwright');
const fs = require('fs');
(async () => {
  const browser = await chromium.launch();
  for (const name of process.argv.slice(2)) {
    const page = await browser.newPage({ viewport: { width: 420, height: 420 } });
    await page.setContent(fs.readFileSync(`${__dirname}/${name}.html`, 'utf8'));
    const shot = (await page.screenshot()).toString('base64');
    const px = await page.evaluate(async shot => {
      const c = document.createElement('canvas'), i = new Image();
      i.src = 'data:image/png;base64,' + shot;
      await i.decode();
      [c.width, c.height] = [i.width, i.height];
      const g = c.getContext('2d');
      g.drawImage(i, 0, 0);
      return [...g.getImageData(0, 0, i.width, i.height).data];
    }, shot);
    const rows = [];
    let same = 0;
    for (let y = 0; y < 420; y++) {
      const row = [];
      for (let x = 0; x < 420; x++) {
        const at = 4 * (420 * y + x), ink = px.slice(at, at + 3).map(v => v.toString(16).padStart(2, '0')).join('');
        const last = row[row.length - 1];
        if (last && last[0] === ink) last[1]++; else row.push([ink, 1]);
      }
      const text = row.map(r => r.join('*')).join(' ');
      if (rows.length && text === rows[rows.length - 1 - (same ? 1 : 0)]) {
        same++;
        if (same > 1) rows.pop();
        rows.push('=' + same);
      } else { same = 0; rows.push(text); }
    }
    fs.writeFileSync(`${__dirname}/${name}.txt`, rows.join('\n') + '\n');
    await page.close();
  }
  await browser.close();
})();
