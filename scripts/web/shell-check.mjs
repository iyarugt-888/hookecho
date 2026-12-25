// Drive a built web/ folder in a real browser through the ways a visit goes wrong: a deploy while
// the visitor is away, a cut or damaged download, no network, and a lost GPU.
//
//   node scripts/web/shell-check.mjs <web-dir> [--old <web-dir>] [--level2 <file.gz>]
//        [--out <dir>] [--proxy-to http://127.0.0.1:8090] [--only name,name]
//
// `--old` is an earlier build, for the upgrade check. `--level2` is a volume to open offline.
// `--proxy-to` is a running `hookecho --serve`, which answers /proxy/ for live data.
// Needs Playwright with its Chromium. Exits 1 if any check fails.
//
// The page is served by a small server in this file, so each check can cut, damage or refuse a
// response, and so the bytes reported are the ones that left it. Text and wasm go out gzipped.
import { createServer, request } from "node:http";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { gzipSync } from "node:zlib";
import { tmpdir, cpus } from "node:os";
import path from "node:path";

const { chromium } = createRequire(import.meta.url)("playwright");
const argv = process.argv.slice(2);
const opt = (name) => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : null);
const NEW = path.resolve(argv[0]);
const OLD = opt("--old") && path.resolve(opt("--old"));
const LEVEL2 = opt("--level2");
const PROXY_TO = opt("--proxy-to");
const OUT = opt("--out");
const ONLY = opt("--only")?.split(",");
if (OUT) mkdirSync(OUT, { recursive: true });

// One tornado warning around Norman, Oklahoma, valid now.
const at = (min) => new Date(Date.now() + min * 60000).toISOString();
const alerts = () => JSON.stringify({
  type: "FeatureCollection",
  features: [{
    type: "Feature",
    id: "https://api.weather.gov/alerts/urn:oid:2.49.0.1.840.0.test",
    geometry: { type: "Polygon", coordinates: [[[-97.9, 35.0], [-97.1, 35.0], [-97.1, 35.6], [-97.9, 35.6], [-97.9, 35.0]]] },
    properties: {
      id: "urn:oid:2.49.0.1.840.0.test", event: "Tornado Warning", severity: "Extreme", certainty: "Observed",
      urgency: "Immediate", status: "Actual", messageType: "Alert", senderName: "Shell check (not a real warning)",
      headline: "TEST FIXTURE", description: "Test fixture, not a real warning.", areaDesc: "Cleveland, OK",
      sent: at(-5), effective: at(-5), onset: at(-5), expires: at(55), ends: at(55),
      geocode: { UGC: ["OKC027"], SAME: ["040027"] },
      parameters: { VTEC: ["/O.NEW.KOUN.TO.W.0001.260101T0000Z-260101T0100Z/"] },
    },
  }],
});

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".ttf": "font/ttf",
  ".png": "image/png", ".webmanifest": "application/manifest+json", ".md": "text/markdown" };
const zipped = new Map();

/// The server: `web` is the folder it serves, `fault(pathname)` may name a way to break a response.
const site = { web: NEW, down: false, fault: () => null, log: [] };
const server = createServer((req, res) => {
  const url = new URL(req.url, "http://x");
  if (site.down) return req.socket.destroy();
  if (url.pathname === "/geo.json") return res.writeHead(404).end();
  if (url.pathname.startsWith("/proxy/api.weather.gov/alerts/active")) {
    return res.writeHead(200, { "content-type": "application/geo+json" }).end(alerts());
  }
  if (url.pathname.startsWith("/proxy/")) {
    if (!PROXY_TO) return res.writeHead(502).end();
    const up = request(PROXY_TO + req.url, { headers: { ...req.headers, host: new URL(PROXY_TO).host } }, (r) => {
      res.writeHead(r.statusCode, r.headers);
      r.pipe(res);
    });
    up.on("error", () => res.writableEnded || res.destroy());
    return req.pipe(up);
  }
  const name = url.pathname === "/" ? "/index.html" : url.pathname;
  const file = path.join(site.web, path.normalize(name));
  if (!file.startsWith(site.web) || !existsSync(file) || !statSync(file).isFile()) return res.writeHead(404).end();
  const ext = path.extname(file);
  let body = readFileSync(file);
  const headers = {
    "content-type": TYPES[ext] ?? "application/octet-stream",
    "cache-control": name.startsWith("/dist/") ? "public, max-age=31536000, immutable" : "no-cache",
  };
  const fault = site.fault(name);
  if (fault === "flip") {
    body = Buffer.from(body);
    body[body.length >> 1] ^= 0xff;
  }
  if (ext !== ".png") {
    const key = createHash("sha1").update(body).digest("hex");
    if (!zipped.has(key)) zipped.set(key, gzipSync(body, { level: 9 }));
    body = zipped.get(key);
    headers["content-encoding"] = "gzip";
  }
  headers["content-length"] = body.length;
  if (fault === "cut") {
    site.log.push({ name, bytes: body.length >> 1, cut: true });
    res.writeHead(200, headers);
    return res.write(body.subarray(0, body.length >> 1), () => setTimeout(() => res.destroy(), 50));
  }
  site.log.push({ name, bytes: body.length });
  res.writeHead(200, headers).end(body);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const ORIGIN = `http://127.0.0.1:${server.address().port}/`;

// No request interception anywhere: it turns off the browser's HTTP cache, which would double the
// bytes of a first visit. The app reaches weather.gov through /proxy/, so the server answers it.
const SOFT_GL = ["--enable-unsafe-swiftshader", "--use-gl=angle", "--use-angle=swiftshader"];
const SOFT_GPU = ["--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader", ...SOFT_GL];
const upstream = process.env.HTTPS_PROXY ?? process.env.https_proxy;

/// A browser with its own empty profile, kept across `restart()`.
async function visitor({ webgpu = false } = {}) {
  const profile = mkdtempSync(path.join(tmpdir(), "shell-check-"));
  const v = { log: [] };
  const open = async () => {
    v.context = await chromium.launchPersistentContext(profile, {
      args: webgpu ? SOFT_GPU : SOFT_GL,
      viewport: { width: 1100, height: 700 },
      ...(upstream && { proxy: { server: upstream, bypass: "127.0.0.1,localhost" } }),
    });
    v.version = v.context.browser()?.version() ?? v.version;
    if (!webgpu) await v.context.addInitScript(() => Object.defineProperty(navigator, "gpu", { value: undefined }));
  };
  await open();
  v.restart = async () => { await v.context.close(); await open(); };
  v.close = async () => { await v.context.close(); rmSync(profile, { recursive: true, force: true }); };
  /// Open the page and wait until the app runs (index.html takes its #boot box away).
  v.visit = async (query = "", { timeout = 90000 } = {}) => {
    const page = await v.context.newPage();
    v.log = [];
    page.on("console", (m) => v.log.push(m.text()));
    page.on("pageerror", (e) => v.log.push(`page error: ${e.message}`));
    site.log = [];
    const t0 = performance.now();
    await page.goto(ORIGIN + query, { waitUntil: "commit" });
    await page.waitForFunction(() => document.body && !document.getElementById("boot") && document.querySelector("canvas"), null, { timeout, polling: 50 });
    const bootMs = Math.round(performance.now() - t0);
    return { page, bootMs, bootBytes: sum(site.log), bootFiles: site.log.length };
  };
  return v;
}
const sum = (log) => log.reduce((n, r) => n + r.bytes, 0);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const panicked = (log) => log.filter((l) => /panicked at|unreachable|page error/.test(l));

/// Wait for the service worker to hold a whole shell.
const settled = (page, version = null) => page.waitForFunction(async (version) => {
  const reg = await navigator.serviceWorker.getRegistration();
  if (!reg?.active || reg.installing || reg.waiting) return false;
  const keys = (await caches.keys()).filter((k) => k.startsWith("shell-"));
  return keys.length === 1 && (!version || keys[0] === `shell-${version}`);
}, version, { timeout: 60000, polling: 250 });
const versionOf = (web) => /"shell-" \+ "([^"]+)"/.exec(readFileSync(path.join(web, "sw.js"), "utf8"))[1];
const wasmOf = (web) => /hookecho_bg-[0-9a-f]{8}\.wasm/.exec(readFileSync(path.join(web, "index.html"), "utf8"))[0];
const shot = (page, name) => OUT && page.screenshot({ path: path.join(OUT, `${name}.png`) });
/// Close the first-run dialog, which covers the map.
const greet = (page) => page.mouse.click(751, 160);
const need = (ok, what) => { if (!ok) throw new Error(what); };

async function goOffline(v) {
  site.down = true;
  await v.context.setOffline(true);
}

/// Kill the browser's GPU process under a running page, which must reload itself and run again.
async function gpuCrash(webgpu) {
  const v = await visitor({ webgpu });
  const all = [];
  const page = await v.context.newPage();
  page.on("console", (m) => all.push(m.text()));
  page.on("pageerror", (e) => all.push(`page error: ${e.message}`));
  const running = () => page.waitForFunction(() => document.body && !document.getElementById("boot") && document.querySelector("canvas"), null, { timeout: 90000 });
  await page.goto(ORIGIN + "#goto=35.3,-97.5,8", { waitUntil: "commit" });
  await running();
  // Software WebGPU can lose its device by itself moments after the start. That is the same event
  // for the page, and the crash below would then hit the page it already reloaded.
  const alone = await page.waitForURL(/relaunched/, { timeout: 6000, waitUntil: "commit" }).then(() => true, () => false);
  const before = all.find((l) => /gpu:/.test(l));
  if (webgpu && !/BrowserWebGpu/.test(before)) { await v.close(); return `skipped: ran on ${before}`; }
  const cdp = await v.context.newCDPSession(page);
  // The answer never comes when the process that would send it is the one that died.
  if (!alone) cdp.send("Browser.crashGpuProcess").catch(() => null);
  await page.waitForURL(/relaunched/, { timeout: 30000, waitUntil: "commit" });
  await running();
  await greet(page);
  await sleep(6000);
  await shot(page, `gpu-crash-${webgpu ? "webgpu" : "webgl2"}`);
  const gpus = all.filter((l) => /gpu:/.test(l));
  const again = all.slice(all.lastIndexOf(gpus.at(-1)));
  need(gpus.length > 1 && /Gl\b/.test(gpus.at(-1)), `after the crash: ${gpus.join(" / ")}`);
  need(!panicked(again).length, panicked(again).join("; "));
  await v.close();
  const lost = all.find((l) => /device lost/.test(l));
  return { cause: alone ? "the browser gave the device up by itself" : "GPU process killed", lost, before, after: gpus.at(-1) };
}

const checks = {
  async "cold and warm"() {
    const v = await visitor();
    const cold = await v.visit();
    await settled(cold.page);
    const total = { bytes: sum(site.log), files: site.log.map((r) => [r.name, r.bytes]) };
    await cold.page.close();
    const warm = await v.visit();
    await sleep(3000);
    const warmBytes = sum(site.log);
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    need(warmBytes < 100000, `a warm visit fetched ${warmBytes} bytes`);
    await v.restart();
    const again = await v.visit();
    await v.close();
    return { coldBootMs: cold.bootMs, coldBootBytes: cold.bootBytes, coldAndOfflineCopyBytes: total.bytes, files: total.files,
      warmBootMs: warm.bootMs, warmBytes, newBrowserProcessBootMs: again.bootMs, newBrowserProcessBytes: again.bootBytes };
  },

  async "offline after one visit"() {
    const v = await visitor();
    const first = await v.visit("#goto=35.3,-97.5,8");
    await settled(first.page);
    await greet(first.page);
    await sleep(9000);
    await shot(first.page, "online");
    // The running page keeps what it has.
    await goOffline(v);
    await sleep(4000);
    await shot(first.page, "offline-same-page");
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await first.page.close();
    // And a new visit starts from the cached shell.
    const later = await v.visit("#goto=35.3,-97.5,8");
    need(later.bootBytes === 0, "the server was down");
    if (LEVEL2) {
      await sleep(3000);
      await greet(later.page);
      await sleep(1000);
      const bytes = readFileSync(LEVEL2).toString("base64");
      await later.page.evaluate(({ bytes, name }) => {
        const raw = Uint8Array.from(atob(bytes), (c) => c.charCodeAt(0));
        const dataTransfer = new DataTransfer();
        dataTransfer.items.add(new File([raw], name, { type: "application/gzip" }));
        const canvas = document.querySelector("canvas");
        for (const type of ["dragenter", "dragover", "drop"]) {
          canvas.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer, clientX: 550, clientY: 350 }));
        }
      }, { bytes, name: path.basename(LEVEL2) });
      await sleep(20000);
    }
    await shot(later.page, "offline-new-visit");
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await v.close();
    return { offlineBootMs: later.bootMs, look: "offline-new-visit.png shows whether the volume opened" };
  },

  async "upgrade from an earlier build"() {
    if (!OLD) return "skipped: no --old build";
    const v = await visitor();
    site.web = OLD;
    const first = await v.visit();
    await settled(first.page, versionOf(OLD));
    await first.page.close();
    site.web = NEW;
    const second = await v.visit();
    // The new worker waits while a page of the old one is open, then takes over.
    await second.page.waitForFunction(async () => (await navigator.serviceWorker.getRegistration())?.waiting, null, { timeout: 60000 }).catch(() => null);
    const bytes = sum(site.log);
    const fetched = site.log.map((r) => r.name);
    await second.page.close();
    await sleep(500);
    const third = await v.visit();
    await settled(third.page, versionOf(NEW));
    await third.page.close();
    await goOffline(v);
    const offline = await v.visit();
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await v.close();
    return { upgradeBytes: bytes, fetched, offlineBootMs: offline.bootMs };
  },

  async "an upgrade that is cut off keeps the old version"() {
    if (!OLD) return "skipped: no --old build";
    // The worker in charge is the old one, so this tests --old's sw.js.
    const v = await visitor();
    site.web = OLD;
    const first = await v.visit();
    await settled(first.page, versionOf(OLD));
    await first.page.close();
    site.web = NEW;
    site.fault = (n) => (n.endsWith(".wasm") ? "cut" : null);
    const page = await v.context.newPage();
    await page.goto(ORIGIN, { waitUntil: "load" });
    await sleep(6000);
    const keys = await page.evaluate(() => caches.keys());
    need(keys.includes(`shell-${versionOf(OLD)}`), `the old shell is gone: ${keys}`);
    await page.close();
    // Offline now, the old version must still come up whole.
    site.fault = () => null;
    await goOffline(v);
    const offline = await v.visit();
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await v.close();
    return { offlineBootMs: offline.bootMs };
  },

  async "a download cut half way is retried"() {
    const v = await visitor();
    let cuts = 0;
    site.fault = (n) => (n.endsWith(".wasm") && cuts++ < 1 ? "cut" : null);
    const { page, bootMs } = await v.visit();
    await settled(page);
    need(cuts > 1, "nothing was cut");
    await v.close();
    return { bootMs, wasmRequests: cuts };
  },

  async "damaged files are replaced"() {
    const v = await visitor();
    // Damaged on the way in, once.
    let flips = 0;
    site.fault = (n) => (n.endsWith(".wasm") && flips++ < 1 ? "flip" : null);
    const first = await v.visit();
    await settled(first.page);
    need(flips > 1, "nothing was damaged");
    // And damaged where it is kept.
    await first.page.evaluate(async (wasm) => {
      const cache = await caches.open((await caches.keys()).find((k) => k.startsWith("shell-")));
      const key = (await cache.keys()).find((r) => r.url.endsWith(wasm));
      const bytes = new Uint8Array(await (await cache.match(key)).arrayBuffer());
      bytes[bytes.length >> 1] ^= 0xff;
      await cache.put(key, new Response(bytes, { headers: { "content-type": "application/wasm" } }));
    }, wasmOf(site.web));
    await first.page.close();
    const second = await v.visit();
    need(second.bootFiles > 0, "the damaged copy was not replaced");
    await v.close();
    return { damagedDownloadBootMs: first.bootMs, damagedCacheBootMs: second.bootMs };
  },

  async "webgl2 without webgpu"() {
    const v = await visitor();
    const { page, bootMs } = await v.visit("#goto=35.3,-97.5,8");
    await sleep(6000);
    const gpu = v.log.find((l) => /gpu:/.test(l));
    await shot(page, "webgl2");
    need(/Gl\b/.test(gpu), `ran on ${gpu}`);
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await v.close();
    return { bootMs, gpu };
  },

  async "a gpu crash on webgpu comes back on webgl2"() {
    return gpuCrash(true);
  },

  async "a gpu crash on webgl2 comes back"() {
    return gpuCrash(false);
  },
};

const report = { date: new Date().toISOString(), cpu: `${cpus().length} x ${cpus()[0].model}`, checks: {} };
let failed = 0;
for (const [name, run] of Object.entries(checks)) {
  if (ONLY && !ONLY.some((o) => name.includes(o))) continue;
  Object.assign(site, { web: NEW, down: false, fault: () => null, log: [] });
  try {
    const result = await run();
    report.checks[name] = result;
    console.log(`${typeof result === "string" ? "--" : "ok"}  ${name}: ${JSON.stringify(result)}`);
  } catch (e) {
    failed++;
    report.checks[name] = { failed: String(e.message ?? e) };
    console.log(`FAIL ${name}: ${e.message ?? e}`);
  }
}
const probe = await chromium.launch();
report.browser = `Chromium ${probe.version()}`;
await probe.close();
if (OUT) writeFileSync(path.join(OUT, "results.json"), JSON.stringify(report, null, 1) + "\n");
console.log(report.browser, report.cpu);
server.close();
server.closeAllConnections();
process.exit(failed ? 1 : 0);
