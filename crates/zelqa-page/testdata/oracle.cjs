// SPDX-License-Identifier: Apache-2.0
// What the pages here say in a grown browser: `node oracle.cjs tree events ... `.
const { chromium } = require('playwright');
const fs = require('fs');
(async () => {
  const browser = await chromium.launch();
  for (const name of process.argv.slice(2)) {
    const page = await browser.newPage({ viewport: { width: 1000, height: 600 }, locale: 'nb-NO' });
    await page.route('**', async route => {
      const url = new URL(route.request().url());
      if (url.pathname === '/echo') {
        const headers = route.request().headers();
        const body = JSON.stringify([route.request().method(), url.search, route.request().postData() || '', headers['content-type'] || '', headers['x-mine'] || '']);
        return route.fulfill({ status: 201, headers: { 'content-type': 'application/json', 'x-back': 'yes' }, body });
      }
      const file = __dirname + url.pathname;
      if (!fs.existsSync(file)) return route.fulfill({ status: 404, body: 'gone' });
      const type = file.endsWith('.js') ? 'text/javascript' : 'text/html; charset=utf-8';
      return route.fulfill({ status: 200, contentType: type, body: fs.readFileSync(file) });
    });
    const said = [];
    page.on('console', m => { if (m.type() === 'log') said.push(m.text()); });
    await page.goto(`https://side.test/${name}.html`);
    await page.waitForTimeout(600);
    fs.writeFileSync(`${__dirname}/${name}.txt`, said.join('\n') + '\n');
    await page.close();
  }
  await browser.close();
})();
