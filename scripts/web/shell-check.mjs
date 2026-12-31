// Drive a built web/ folder in a real browser through the ways a visit goes wrong: a deploy while
// the visitor is away, a cut or damaged download, no network, and a lost GPU.
//
//   node scripts/web/shell-check.mjs <web-dir> [--old <web-dir>] [--level2 <file.gz>]
//        [--out <dir>] [--proxy-to http://127.0.0.1:8090] [--only name,name]
//
// `--old` is an earlier build, for the upgrade check. `--level2` is a volume to open offline.
// `--proxy-to` is a running `hookecho --serve`, which answers /proxy/ for live data.
// `--record <named.wasm> --out <dir>` runs an instrumented copy of the wasm instead and saves which
// functions were called, for scripts/web/split.py --record. build.sh leaves named.wasm where
// HOOKECHO_KEEP_NAMED_WASM says; wasm-split must be on PATH.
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
import { execFileSync } from "node:child_process";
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
const RECORD = opt("--record");
let instrumented = null;
let recorded = null; // its name: the page checks a file against the digest there
if (RECORD) {
  const file = path.join(OUT, "instrumented.wasm");
  execFileSync("wasm-split", ["--instrument", "-all", RECORD, "-o", file]);
  instrumented = readFileSync(file);
  rmSync(file);
  recorded = `hookecho_bg-${createHash("sha256").update(instrumented).digest("hex").slice(0, 8)}.wasm`;
}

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
/// `link` holds everything to one line: { rate: bytes a second, delay: ms before each answer }.
const site = { web: NEW, down: false, fault: () => null, geo: null, dataDown: false, log: [], link: null };
let lineFree = 0;
async function paced(res, body) {
  for (let i = 0; i < body.length && !res.destroyed; i += 8192) {
    const part = body.subarray(i, i + 8192);
    lineFree = Math.max(lineFree, performance.now()) + (part.length / site.link.rate) * 1000;
    await new Promise((r) => setTimeout(r, lineFree - performance.now()));
    res.write(part);
  }
  res.end();
}
const send = (res, body) => (site.link ? paced(res, body) : res.end(body));
const server = createServer(async (req, res) => {
  if (site.link) await new Promise((r) => setTimeout(r, site.link.delay));
  const url = new URL(req.url, "http://x");
  if (site.down) return req.socket.destroy();
  if (url.pathname === "/geo.json") {
    return site.geo ? res.writeHead(200, { "content-type": "application/json" }).end(site.geo) : res.writeHead(404).end();
  }
  if (url.pathname.startsWith("/proxy/api.weather.gov/alerts/active")) {
    return res.writeHead(200, { "content-type": "application/geo+json" }).end(alerts());
  }
  if (url.pathname.startsWith("/proxy/")) {
    if (site.dataDown) return url.pathname.length % 2 ? res.writeHead(503).end() : req.socket.destroy();
    if (!PROXY_TO) return res.writeHead(502).end();
    const up = request(PROXY_TO + req.url, { headers: { ...req.headers, host: new URL(PROXY_TO).host } }, (r) => {
      const start = Date.now();
      const done = (bytes) => site.log.push({ name: req.url.slice(0, 160), bytes, data: true, start, end: Date.now() });
      if (!site.link) {
        let n = 0;
        r.on("data", (d) => (n += d.length)).on("end", () => done(n));
        res.writeHead(r.statusCode, r.headers);
        return r.pipe(res);
      }
      const all = [];
      r.on("data", (d) => all.push(d)).on("end", async () => {
        const body = Buffer.concat(all);
        res.writeHead(r.statusCode, r.headers);
        await paced(res, body);
        done(body.length);
      });
    });
    up.on("error", () => res.writableEnded || res.destroy());
    return req.pipe(up);
  }
  let name = url.pathname.endsWith("/") ? `${url.pathname}index.html` : url.pathname;
  if (recorded && name.endsWith(recorded)) name = `/dist/${wasmOf(site.web)}`;
  const file = path.join(site.web, path.normalize(name));
  if (!file.startsWith(site.web) || !existsSync(file) || !statSync(file).isFile()) return res.writeHead(404).end();
  const ext = path.extname(file);
  let body = instrumented && /hookecho_bg-.*\.wasm$/.test(name) ? instrumented : readFileSync(file);
  if (recorded && name === "/index.html") body = Buffer.from(body.toString().replaceAll(wasmOf(site.web), recorded));
  const headers = {
    "content-type": TYPES[ext] ?? "application/octet-stream",
    "cache-control": name.startsWith("/dist/") ? "public, max-age=31536000, immutable" : "no-cache",
  };
  const fault = site.fault(name);
  if (fault === "missing") return res.writeHead(404).end();
  // What a host that answers everything with the page gives for a file it no longer has.
  if (fault === "page") return res.writeHead(200, { "content-type": "text/html" }).end("<!doctype html><title>HookEcho</title>");
  if (fault === "old") body = readFileSync(path.join(OLD, "dist", restOf(OLD)));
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
  if (fault === "slow") {
    site.log.push({ name, bytes: body.length });
    return setTimeout(() => res.writeHead(200, headers).end(body), 12000);
  }
  if (fault === "cut") {
    site.log.push({ name, bytes: body.length >> 1, cut: true });
    res.writeHead(200, headers);
    return res.write(body.subarray(0, body.length >> 1), () => setTimeout(() => res.destroy(), 50));
  }
  site.log.push({ name, bytes: body.length });
  res.writeHead(200, headers);
  send(res, body);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const ORIGIN = `http://127.0.0.1:${server.address().port}/`;

// No request interception anywhere: it turns off the browser's HTTP cache, which would double the
// bytes of a first visit. The app reaches weather.gov through /proxy/, so the server answers it.
const SOFT_GL = ["--enable-unsafe-swiftshader", "--use-gl=angle", "--use-angle=swiftshader"];
const SOFT_GPU = ["--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader", ...SOFT_GL];
const upstream = process.env.HTTPS_PROXY ?? process.env.https_proxy;

const NO_GPU = ["--disable-gpu", "--disable-software-rasterizer", "--disable-3d-apis"];

/// A browser with its own empty profile, kept across `restart()`.
async function visitor({ webgpu = false, noGpu = false } = {}) {
  const profile = mkdtempSync(path.join(tmpdir(), "shell-check-"));
  const v = { log: [] };
  const open = async () => {
    v.context = await chromium.launchPersistentContext(profile, {
      args: noGpu ? NO_GPU : webgpu ? SOFT_GPU : SOFT_GL,
      viewport: { width: 1100, height: 700 },
      ...(upstream && { proxy: { server: upstream, bypass: "127.0.0.1,localhost" } }),
    });
    v.version = v.context.browser()?.version() ?? v.version;
    if (!webgpu) await v.context.addInitScript(() => Object.defineProperty(navigator, "gpu", { value: undefined }));
  };
  const stamp = () => v.context.addInitScript(STAMPS);
  await open();
  await stamp();
  v.restart = async () => { await v.context.close(); await open(); await stamp(); };
  v.close = async () => { await v.context.close(); rmSync(profile, { recursive: true, force: true }); };
  /// Open the page and wait until the app runs (index.html takes its #boot box away).
  v.visit = async (query = "", { timeout = 45000 } = {}) => {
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
// Live data is counted apart: how much there is depends on the weather.
const sum = (log) => log.filter((r) => !r.data).reduce((n, r) => n + r.bytes, 0);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const panicked = (log) => log.filter((l) => /panicked at|unreachable|page error/.test(l));

/// `waitForFunction` takes the promise of an async test for a yes, so those are asked from here.
async function until(page, test, arg, what, timeout = 60000) {
  for (const t0 = performance.now(); performance.now() - t0 < timeout; await sleep(250)) {
    if (await page.evaluate(test, arg)) return;
  }
  throw new Error(`${what}: not within ${timeout / 1000} s`);
}
/// Wait for the service worker to hold a whole shell.
const settled = (page, version = null) => until(page, async (version) => {
  const reg = await navigator.serviceWorker.getRegistration();
  if (!reg?.active || reg.installing || reg.waiting) return false;
  const keys = (await caches.keys()).filter((k) => k.startsWith("shell-"));
  return keys.length === 1 && (!version || keys[0] === `shell-${version}`);
}, version, "the offline copy");
const waitingWorker = async () => !!(await navigator.serviceWorker.getRegistration())?.waiting;
const versionOf = (web) => /"shell-" \+ "([^"]+)"/.exec(readFileSync(path.join(web, "sw.js"), "utf8"))[1];
const wasmOf = (web) => /hookecho_bg-[0-9a-f]{8}\.wasm/.exec(readFileSync(path.join(web, "index.html"), "utf8"))[0];
const restOf = (web) => /hookecho_rest-[0-9a-f]{8}\.wasm/.exec(readFileSync(path.join(web, "index.html"), "utf8"))[0];
const shot = (page, name) => OUT && page.screenshot({ path: path.join(OUT, `${name}.png`) });
/// Close the first-run dialog, which covers the map.
const greet = (page) => page.mouse.click(751, 160);
/// The radar and warning flows: live radar, the map, products, the warning list, playback.
async function tour(page) {
  const { mouse } = page;
  await greet(page);
  await sleep(20000);
  await mouse.move(900, 350);
  await mouse.down();
  await mouse.move(850, 300, { steps: 8 });
  await mouse.up();
  await mouse.wheel(0, -400);
  await sleep(2500);
  await mouse.wheel(0, 500);
  await sleep(1500);
  await mouse.click(880, 350);
  await sleep(1500);
  for (const y of [248, 274, 300, 378, 404, 430, 222]) { // products in the layer list
    await mouse.click(150, y);
    await sleep(2000);
  }
  site.dataDown = true; // the live data stops answering for a while
  await mouse.wheel(0, 300);
  await sleep(12000);
  site.dataDown = false;
  await mouse.click(660, 22); // the warning list
  await sleep(2500);
  await mouse.click(945, 180);
  await sleep(2000);
  await mouse.click(94, 601); // play, then stop
  await sleep(15000);
  await mouse.click(94, 601);
  await sleep(3000);
}
/// Save which functions an instrumented page or worker has called.
async function record(target, name) {
  if (!RECORD) return;
  const b64 = await target.evaluate(() => {
    const w = globalThis.__wasmRest.exports;
    const at = w.memory.grow(32) * 65536;
    const n = w.__write_profile(at, 32 * 65536);
    const bytes = new Uint8Array(w.memory.buffer, at, n);
    let text = "";
    for (let i = 0; i < n; i += 32768) text += String.fromCharCode(...bytes.subarray(i, i + 32768));
    return btoa(text);
  });
  writeFileSync(path.join(OUT, `${name}.prof`), Buffer.from(b64, "base64"));
}
/// Drop a file on the map, as someone opening a saved volume would.
async function dropFile(page, file) {
  const bytes = readFileSync(file).toString("base64");
  await page.evaluate(({ bytes, name }) => {
    const raw = Uint8Array.from(atob(bytes), (c) => c.charCodeAt(0));
    const dataTransfer = new DataTransfer();
    dataTransfer.items.add(new File([raw], name, { type: "application/gzip" }));
    const canvas = document.querySelector("canvas");
    for (const type of ["dragenter", "dragover", "drop"]) {
      canvas.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer, clientX: 550, clientY: 350 }));
    }
  }, { bytes, name: path.basename(file) });
}
/// Run in the page before anything else: when the app runs, answers, has radar, and has its tools.
const STAMPS = () => {
  const t = (globalThis.__stamps = {});
  const mark = (name) => (t[name] ??= Math.round(performance.now()));
  // The bridge every volume and live chunk is decoded through.
  let bridge;
  Object.defineProperty(globalThis, "__decodeVolume", {
    configurable: true,
    get: () => bridge,
    set: (f) => (bridge = async (...args) => {
      mark("firstRadarReceivedMs");
      const out = await f(...args);
      // Drawn in one of the next frames.
      requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(() => mark("firstRadarMs"))));
      return out;
    }),
  });
  let last = performance.now();
  let calm = 0;
  const tick = setInterval(() => {
    const now = performance.now();
    const late = now - last - 50;
    last = now;
    if (!t.runningMs && document.body && !document.getElementById("boot") && document.querySelector("canvas")) mark("runningMs");
    if (globalThis.__wasmRest?.ready) mark("toolsReadyMs");
    // Interactive: half a second in which nothing would have waited 100 ms for an answer.
    calm = t.runningMs && late < 100 ? calm + 1 : 0;
    if (calm === 10) t.interactiveMs ??= Math.round(now - 500);
    if (t.interactiveMs && t.toolsReadyMs && t.firstRadarMs) clearInterval(tick);
  }, 50);
};

/// Click a tool while the second file is broken in the way `fault` says. The app must hold, ask,
/// and open the tool once the file is whole, in the same page with the same memory.
async function brokenRest(fault) {
  if (fault === "old" && !OLD) return "skipped: no --old build";
  const v = await visitor();
  site.fault = (n) => (isRest(n) ? fault : null);
  site.geo = JSON.stringify([-97.5, 35.3]);
  const { page } = await v.visit("#goto=35.3,-97.5,8");
  await page.waitForFunction(() => globalThis.__stamps.firstRadarMs, null, { timeout: 30000 }).catch(() => null);
  await sleep(2000);
  await greet(page);
  await sleep(1000);
  need(!(await page.evaluate(() => globalThis.__wasmRest.ready)), "the broken file was accepted");
  await page.evaluate(() => (globalThis.__same = globalThis.__wasmRest.exports.memory));
  const asked = [];
  page.on("dialog", async (d) => {
    asked.push(d.message().split("\n")[0]);
    // Still broken at the first question, whole at the second.
    if (asked.length === 2) site.fault = () => null;
    await d.accept();
  });
  if (LEVEL2) {
    await dropFile(page, LEVEL2); // the open case
    await sleep(9000);
  }
  const askedByImport = asked.length;
  await shot(page, `rest-${fault}-before`);
  for (const x of [232, 306, 460, 524]) { // Models, Satellite, Analysis, GIS
    await page.mouse.click(x, 21);
    await sleep(1200);
    if (asked.length) break;
  }
  await sleep(3000);
  await shot(page, `rest-${fault}-after`);
  need(asked.length >= 2, `asked ${asked.length} times`);
  const kept = await page.evaluate(() => globalThis.__wasmRest.ready && globalThis.__same === globalThis.__wasmRest.exports.memory && !document.getElementById("boot"));
  need(kept, "the page did not carry on");
  need(!panicked(v.log).length, panicked(v.log).join("; "));
  const radar = await page.evaluate(() => globalThis.__stamps.firstRadarMs ?? null);
  await v.close();
  return { asked: asked.length, askedByImport, question: asked[0], radarMs: radar };
}

const isRest = (name) => name.includes("hookecho_rest");
const early = (log) => log.filter((l) => /loading the rest/.test(l));
const need = (ok, what) => { if (!ok) throw new Error(what); };

async function goOffline(v) {
  if (RECORD) return; // the instrumented copy does not match its name, so there is no offline copy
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
    if (!RECORD) await settled(cold.page);
    const total = { bytes: sum(site.log), files: site.log.map((r) => [r.name, r.bytes]) };
    await cold.page.close();
    const warm = await v.visit();
    await sleep(3000);
    const warmBytes = sum(site.log);
    await record(warm.page, "no-place"); // no #goto, and /geo.json gives none
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    need(!early(v.log).length, `the start needed the second file: ${early(v.log)[0]}`);
    need(RECORD || warmBytes < 100000, `a warm visit fetched ${warmBytes} bytes`);
    await v.restart();
    const again = await v.visit();
    await v.close();
    return { coldBootMs: cold.bootMs, coldBootBytes: cold.bootBytes, coldAndOfflineCopyBytes: total.bytes, files: total.files,
      warmBootMs: warm.bootMs, warmBytes, newBrowserProcessBootMs: again.bootMs, newBrowserProcessBytes: again.bootBytes };
  },

  async "offline after one visit"() {
    const v = await visitor();
    const first = await v.visit("#goto=35.3,-97.5,8");
    if (!RECORD) await settled(first.page);
    await greet(first.page);
    await sleep(9000);
    await shot(first.page, "online");
    // The running page keeps what it has.
    await goOffline(v);
    await sleep(4000);
    await shot(first.page, "offline-same-page");
    await record(first.page, "offline-same");
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await first.page.close();
    // And a new visit starts from the cached shell.
    const later = await v.visit("#goto=35.3,-97.5,8");
    need(RECORD || later.bootBytes === 0, "the server was down");
    if (LEVEL2) {
      await sleep(3000);
      await greet(later.page);
      await sleep(1000);
      await dropFile(later.page, LEVEL2);
      await sleep(20000);
    }
    await shot(later.page, "offline-new-visit");
    await record(later.page, "offline-new");
    for (const [i, w] of later.page.workers().entries()) await record(w, `offline-worker-${i}`);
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
    await until(second.page, waitingWorker, null, "the new version");
    const bytes = sum(site.log);
    const fetched = site.log.filter((r) => !r.data).map((r) => r.name);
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

  async "radar and warnings without the second wasm file"() {
    const v = await visitor();
    site.fault = (n) => (isRest(n) ? "missing" : null);
    site.geo = JSON.stringify([-97.5, 35.3]);
    const { page } = await v.visit();
    await tour(page);
    await shot(page, "without-rest");
    await record(page, "tour");
    for (const [i, w] of page.workers().entries()) await record(w, `tour-worker-${i}`);
    const asked = early(v.log).length;
    need(!asked, `${asked} calls needed the second file: ${early(v.log)[0]} (named in target/wasm-stand-ins.txt)`);
    await v.close();
    return { look: "without-rest.png shows live radar and the test warning" };
  },

  async "webgpu without the second wasm file"() {
    const v = await visitor({ webgpu: true });
    site.fault = (n) => (isRest(n) ? "missing" : null);
    // Placed by the host's /geo.json, where the other checks give a place.
    site.geo = JSON.stringify([-97.44, 35.22]);
    const { page } = await v.visit();
    await sleep(1000);
    await record(page, "webgpu").catch(() => null); // software WebGPU may have reloaded the page
    await sleep(8000);
    await record(page, "webgpu-later");
    const asked = early(v.log).length;
    need(!asked, `${asked} calls needed the second file: ${early(v.log)[0]} (named in target/wasm-stand-ins.txt)`);
    await v.close();
    return { gpu: v.log.find((l) => /gpu:/.test(l)) };
  },

  async "a tool opened before the second wasm file is there"() {
    const v = await visitor();
    site.fault = (n) => (isRest(n) ? "slow" : null);
    const { page } = await v.visit("#goto=35.3,-97.5,8");
    await sleep(1500);
    await greet(page);
    await sleep(500);
    for (const x of [232, 306, 460, 524]) { // Models, Satellite, Analysis, GIS
      await page.mouse.click(x, 21);
      await sleep(700);
    }
    await sleep(16000);
    await shot(page, "early-tool");
    need(early(v.log).length, "nothing asked for the second file early");
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await v.close();
    return { log: early(v.log)[0] };
  },

  async "a missing second file"() { return brokenRest("missing"); },
  async "a page sent for the second file"() { return brokenRest("page"); },
  async "a corrupted second file"() { return brokenRest("flip"); },
  async "an interrupted second file"() { return brokenRest("cut"); },
  async "the second file of an older build"() { return brokenRest("old"); },

  /// 1.6 Mbit/s and 150 ms, what Lighthouse calls slow 4G; one line for everything.
  async "a slow line"() {
    const v = await visitor();
    site.link = { rate: 200_000, delay: 150 };
    site.geo = JSON.stringify([-97.5, 35.3]);
    const out = {};
    for (const name of ["cold", "warm"]) {
      const { page } = await v.visit("", { timeout: 180000 });
      const all = ["runningMs", "interactiveMs", "firstRadarMs", "toolsReadyMs"];
      await page.waitForFunction((all) => all.every((k) => globalThis.__stamps[k]), all, { timeout: 180000, polling: 250 }).catch(() => null);
      out[name] = await page.evaluate(() => globalThis.__stamps);
      await shot(page, `slow-${name}`);
      out[name].resources = await page.evaluate(() => performance.getEntriesByType("resource").map((r) => ({
        name: r.name.replace(location.origin, "").slice(0, 120), bytes: r.transferSize, from: Math.round(r.startTime), to: Math.round(r.responseEnd) })));
      if (name === "cold") await settled(page);
      const data = site.log.filter((r) => r.data);
      out[name].appBytes = sum(site.log);
      out[name].dataBytes = data.reduce((n, r) => n + r.bytes, 0);
      await page.close();
    }
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await v.close();
    return out;
  },

  /// The same line, and a deploy since the last visit.
  async "an upgrade on a slow line"() {
    if (!OLD) return "skipped: no --old build";
    const v = await visitor();
    site.web = OLD;
    const first = await v.visit();
    await settled(first.page, versionOf(OLD));
    await first.page.close();
    site.web = NEW;
    site.link = { rate: 200_000, delay: 150 };
    const during = await v.visit("", { timeout: 180000 });
    await until(during.page, waitingWorker, null, "the new version", 180000);
    const waiting = await during.page.evaluate(() => Math.round(performance.now()));
    const bytes = sum(site.log);
    await during.page.close();
    await sleep(500);
    const after = await v.visit("", { timeout: 180000 });
    await settled(after.page, versionOf(NEW));
    need(!panicked(v.log).length, panicked(v.log).join("; "));
    await v.close();
    return { firstVisitAfterDeployMs: during.bootMs, newVersionStoredMs: waiting, bytes, nextVisitMs: after.bootMs };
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

  async "a second gpu crash is not a frozen map"() {
    const v = await visitor();
    const page = await v.context.newPage();
    const running = () => page.waitForFunction(() => document.body && !document.getElementById("boot") && document.querySelector("canvas"), null, { timeout: 90000 });
    const crash = async () => (await v.context.newCDPSession(page)).send("Browser.crashGpuProcess").catch(() => null);
    await page.goto(ORIGIN + "#goto=35.3,-97.5,8", { waitUntil: "commit" });
    await running();
    crash();
    await page.waitForURL(/relaunched/, { timeout: 30000, waitUntil: "commit" });
    await running();
    crash();
    await page.waitForFunction(() => /no longer updating/.test(document.getElementById("boot")?.textContent), null, { timeout: 30000 });
    const lite = await page.getAttribute("#boot a", "href");
    await shot(page, "gpu-crash-twice");
    need(lite === "/lite/", `the way out is ${lite}`);
    await v.close();
    return { says: "the map is no longer updating", lite };
  },

  async "a browser that cannot draw is told so"() {
    const v = await visitor({ noGpu: true });
    const page = await v.context.newPage();
    await page.goto(ORIGIN, { waitUntil: "commit" });
    await page.waitForFunction(() => /WebGPU or WebGL2/.test(document.getElementById("boot")?.textContent), null, { timeout: 45000 });
    await shot(page, "no-gpu");
    await page.click("#boot a");
    // The lite viewer is the promise made there, so it has to start in this same browser.
    await page.waitForFunction(() => location.pathname === "/lite/" && document.querySelectorAll("#site option").length > 100, null, { timeout: 30000 });
    await sleep(3000);
    await shot(page, "no-gpu-lite");
    await v.close();
    return { opened: "/lite/" };
  },

  async "the lite viewer retries a cut download"() {
    const v = await visitor({ noGpu: true });
    let cuts = 0;
    site.fault = (n) => (/lite_bg.*\.wasm$/.test(n) && cuts++ < 1 ? "cut" : null);
    const page = await v.context.newPage();
    site.log = [];
    await page.goto(ORIGIN + "lite/?site=KTLX", { waitUntil: "commit" });
    await page.waitForFunction(() => !/Loading/.test(document.getElementById("time")?.textContent ?? "Loading"), null, { timeout: 60000 });
    const said = await page.textContent("#time");
    need(cuts > 1 && !/could not start/.test(said), said);
    const bytes = sum(site.log);
    await shot(page, "lite");
    await v.close();
    return { said, bytes };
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
  Object.assign(site, { web: NEW, down: false, fault: () => null, geo: null, dataDown: false, log: [], link: null });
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
