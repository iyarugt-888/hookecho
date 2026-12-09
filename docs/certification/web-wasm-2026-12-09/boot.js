const { chromium } = require('playwright');
(async () => {
  const out = process.argv[2];
  const browser = await chromium.launch({
    args: JSON.parse(process.env.ARGS || '[]'),
    proxy: { server: process.env.HTTPS_PROXY, bypass: '127.0.0.1,localhost' },
  });
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1 });
  const log = [];
  page.on('console', m => log.push(`[${m.type()}] ${m.text()}`.slice(0, 400)));
  page.on('pageerror', e => log.push(`[pageerror] ${e.message}`.slice(0, 400)));
  const failed = [];
  page.on('requestfailed', r => failed.push(`${r.failure()?.errorText} ${r.url()}`.slice(0, 200)));
  const t0 = Date.now();
  await page.goto('http://127.0.0.1:8080/', { waitUntil: 'load' });
  const gpu = process.env.PROBE ? await page.evaluate(async () => {
    if (!navigator.gpu) return 'navigator.gpu missing';
    const a = await navigator.gpu.requestAdapter();
    return a ? 'adapter ok' : 'no adapter';
  }) : 'not probed';
  log.push(`[probe] webgpu: ${gpu}`);
  for (const s of [10, 30, 60]) {
    await page.waitForTimeout((s * 1000) - (Date.now() - t0) > 0 ? (s * 1000) - (Date.now() - t0) : 0);
    await page.screenshot({ path: `${out}/boot-${s}s.png` });
  }
  require('fs').writeFileSync(`${out}/console.txt`, log.join('\n') + '\n--- failed requests ---\n' + failed.join('\n') + '\n');
  await browser.close();
})();
