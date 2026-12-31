// `node --test web/sw.test.mjs`
//
// Runs the real worker source against an in-memory Cache Storage and a scriptable network, so a
// deploy can be interrupted, damaged or overtaken on demand.
import test from "node:test";
import assert from "node:assert/strict";
import vm from "node:vm";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

const SOURCE = readFileSync(new URL("./sw.src.js", import.meta.url), "utf8");
const ORIGIN = "https://app.test";
const hashed = (stem, body, ext = "js") =>
  `/dist/${stem}-${createHash("sha256").update(body).digest("hex").slice(0, 8)}.${ext}`;

class Cache {
  constructor(fetch) { this.fetch = fetch; }
  store = new Map();
  key = (k) => new URL(k.url ?? k, ORIGIN).pathname;
  async match(k) { return this.store.get(this.key(k))?.clone(); }
  async put(k, res) { this.store.set(this.key(k), res); }
  // Atomic, like the real one: nothing is stored unless every response is a success.
  async addAll(paths) {
    const got = await Promise.all(paths.map((p) => this.fetch(p)));
    if (got.some((r) => !r.ok)) throw new TypeError("addAll");
    paths.forEach((p, i) => this.put(p, got[i]));
  }
  async delete(k) { return this.store.delete(this.key(k)); }
  async keys() { return [...this.store.keys()].map((p) => ({ url: ORIGIN + p })); }
}

class Browser {
  caches = new Map();
  log = [];
  net = {};
  storage = {
    open: async (k) => this.caches.get(k) ?? this.caches.set(k, new Cache(this.fetch)).get(k),
    keys: async () => [...this.caches.keys()],
    delete: async (k) => this.caches.delete(k),
    match: async (k) => {
      for (const c of this.caches.values()) { const r = await c.match(k); if (r) return r; }
    },
  };
  fetch = async (req, opts = {}) => {
    const path = new URL(req.url ?? req, ORIGIN).pathname;
    this.log.push(`${path} ${opts.cache ?? ""}`.trim());
    const reply = this.net[path];
    const body = typeof reply === "function" ? reply(opts) : reply;
    if (body === undefined || body === null) throw new TypeError("offline");
    return typeof body === "number" ? new Response("err", { status: body }) : new Response(body);
  };
  /// Load the worker of one build. Returns what the browser would call.
  worker(version, glue, shell) {
    const on = {};
    const self = {
      location: { origin: ORIGIN },
      clients: { claim: async () => {} },
      addEventListener: (type, fn) => (on[type] = fn),
    };
    vm.runInNewContext(
      SOURCE.replace("__SHELL__", JSON.stringify(shell))
        .replace("__VERSION__", JSON.stringify(version))
        .replace("__PAGE_GLUE__", JSON.stringify(glue)),
      { self, caches: this.storage, fetch: this.fetch, crypto, Response, URL, console, Uint8Array },
    );
    const run = async (type) => {
      let done;
      on[type]({ waitUntil: (p) => (done = p) });
      await done;
    };
    return {
      install: () => run("install"),
      activate: () => run("activate"),
      get: async (path, mode = "no-cors") => {
        let answer;
        on.fetch({
          request: { url: ORIGIN + path, method: "GET", mode },
          respondWith: (p) => (answer = p),
        });
        return answer;
      },
    };
  }
}

const FONT = hashed("font", "font", "ttf");
function deploy(browser, n) {
  const glue = `glue ${n}`;
  const js = hashed("hookecho", glue);
  browser.net["/"] = `<script src=".${js}">`;
  browser.net[js] = glue;
  browser.net[FONT] = "font";
  return { js, worker: browser.worker(`v${n}`, js.slice(1), ["/", js, FONT]) };
}
const body = async (res) => (await res).text();

test("after one good load the app opens offline", async () => {
  const b = new Browser();
  const { js, worker } = deploy(b, 1);
  await worker.install();
  await worker.activate();
  b.net = {};
  assert.match(await body(worker.get("/", "navigate")), new RegExp(js));
  assert.equal(await body(worker.get(js)), "glue 1");
});

test("a newer page seen online never displaces the page that matches the offline files", async () => {
  const b = new Browser();
  const old = deploy(b, 1);
  await old.worker.install();
  await old.worker.activate();
  const next = deploy(b, 2);
  assert.match(await body(old.worker.get("/", "navigate")), new RegExp(next.js), "online: newest");
  b.net = {};
  const page = await body(old.worker.get("/", "navigate"));
  assert.match(page, new RegExp(old.js));
  assert.equal(await body(old.worker.get(old.js)), "glue 1");
});

test("an interrupted upgrade leaves the old shell in charge and resumes where it stopped", async () => {
  const b = new Browser();
  const old = deploy(b, 1);
  await old.worker.install();
  await old.worker.activate();
  const next = deploy(b, 2);
  const whole = b.net;
  b.net = { ...whole, [next.js]: null };
  await assert.rejects(next.worker.install(), /offline/);
  b.net = {};
  assert.match(await body(old.worker.get("/", "navigate")), new RegExp(old.js));

  b.net = whole;
  b.log = [];
  await next.worker.install();
  await next.worker.activate();
  assert.deepEqual(b.log.sort(), ["/ no-cache", `${next.js} default`].sort(), "the font is not refetched");
  assert.deepEqual([...b.caches.keys()], ["shell-v2"]);
});

test("a damaged file is fetched past the HTTP cache, and never stored", async () => {
  const b = new Browser();
  const { js, worker } = deploy(b, 1);
  b.net[js] = ({ cache }) => (cache === "reload" ? "glue 1" : "gl");
  await worker.install();
  b.net = {};
  assert.equal(await body(worker.get(js)), "glue 1");

  const c = new Browser();
  const bad = deploy(c, 1);
  c.net[bad.js] = "gl";
  await assert.rejects(bad.worker.install(), /damaged/);
  assert.equal(await (await c.storage.open("shell-v1")).match(bad.js), undefined);
});

test("a page from another deploy fails the install", async () => {
  const b = new Browser();
  const { worker } = deploy(b, 1);
  b.net["/"] = "<script src=./dist/hookecho-ffffffff.js>";
  await assert.rejects(worker.install(), /another deploy/);
});

test("a map tile is kept, the newest satellite picture is not", async () => {
  const b = new Browser();
  const { worker } = deploy(b, 1);
  await worker.install();
  const gibs = "/proxy/gibs.earthdata.nasa.gov/wmts/epsg3857/best/GOES-East_ABI_GeoColor/default";
  const road = "/proxy/basemap.nationalmap.gov/arcgis/rest/services/USGSTopo/MapServer/tile/5/12/7";
  const frame = `${gibs}/2026-12-29T20:00:00Z/GoogleMapsCompatible_Level7/5/12/7.png`;
  for (const path of [road, frame]) {
    b.net[path] = "first";
    await worker.get(path);
    await new Promise((r) => setTimeout(r));
    b.net[path] = "second";
    assert.equal(await body(worker.get(path)), "first", path);
  }
  const newest = `${gibs}/default/GoogleMapsCompatible_Level7/5/12/7.png`;
  b.net[newest] = "first";
  assert.equal(await worker.get(newest), undefined, "left to the network");
});

test("a broken server falls back to the shell; live data and lite are never touched", async () => {
  const b = new Browser();
  const { js, worker } = deploy(b, 1);
  await worker.install();
  b.net = { "/": 502 };
  assert.match(await body(worker.get("/", "navigate")), new RegExp(js));
  assert.equal(await worker.get("/proxy/api.weather.gov/alerts/active"), undefined);
  assert.equal(await worker.get("/lite/", "navigate"), undefined);
});
