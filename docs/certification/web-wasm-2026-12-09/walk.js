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
  await page.waitForTimeout(15000);
  const shot = async n => page.screenshot({ path: `${out}/${n}.png` });
  await shot('1-opened');
  await page.mouse.click(489, 586); // Welcome: "Show me the radar"
  await page.waitForTimeout(4000);
  await shot('2-welcome-closed');
  const downloads = [];
  page.on('download', async d => { const p = `${out}/dl-${d.suggestedFilename()}`; await d.saveAs(p); downloads.push(p); log.push('[download] ' + d.suggestedFilename()); });
  if (process.env.STEPS) for (const st of JSON.parse(process.env.STEPS)) {
    if (st[0] === 'click') await page.mouse.click(st[1], st[2]);
    if (st[0] === 'move') await page.mouse.move(st[1], st[2]);
    if (st[0] === 'key') await page.keyboard.press(st[1]);
    if (st[0] === 'drag') { await page.mouse.move(st[1], st[2]); await page.mouse.down(); await page.mouse.move(st[5], st[6], { steps: 12 }); await page.mouse.up(); }
    await page.waitForTimeout(st[3] || 3000);
    if (st[4]) await shot(st[4]);
  }
  await page.waitForTimeout(5000);
  require('fs').writeFileSync(`${out}/console.txt`, log.join('\n'));
  await browser.close();
})();
