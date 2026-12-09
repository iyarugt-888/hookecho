const { chromium } = require('playwright');
(async () => {
  const out = process.argv[2];
  const browser = await chromium.launch({ args: JSON.parse(process.env.ARGS || '[]'), proxy: { server: process.env.HTTPS_PROXY, bypass: '127.0.0.1,localhost' } });
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1 });
  const log = [];
  page.on('console', m => log.push(`[${m.type()}] ${m.text()}`.slice(0, 300)));
  page.on('pageerror', e => log.push(`[pageerror] ${e.message}`.slice(0, 300)));
  await page.goto('http://127.0.0.1:8080/', { waitUntil: 'load' });
  await page.waitForTimeout(25000);
  const r = await page.evaluate(async () => {
    const names = ['KTLX20130520_200356_V06.gz', 'KTLX20130520_200811_V06.gz'];
    const dt = new DataTransfer();
    for (const n of names) {
      const b = await (await fetch('/_fixture/' + n)).arrayBuffer();
      dt.items.add(new File([b], n, { type: 'application/gzip' }));
    }
    const c = document.querySelector('canvas');
    const rect = c.getBoundingClientRect();
    const o = { bubbles: true, cancelable: true, dataTransfer: dt, clientX: rect.x + rect.width / 2, clientY: rect.y + rect.height / 2 };
    c.dispatchEvent(new DragEvent('dragenter', o));
    c.dispatchEvent(new DragEvent('dragover', o));
    c.dispatchEvent(new DragEvent('drop', o));
    return dt.files.length + ' files dropped';
  });
  log.push('[probe] ' + r);
  for (const s of [10, 40]) {
    await page.waitForTimeout(s === 10 ? 10000 : 30000);
    await page.screenshot({ path: `${out}/drop-${s}s.png` });
  }
  require('fs').writeFileSync(`${out}/drop-console.txt`, log.join('\n'));
  await browser.close();
})();
