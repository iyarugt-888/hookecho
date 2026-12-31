// `node --test web/lite.test.mjs`
//
// Runs the real page script of the lite viewer over a stand-in page, viewer and network, so a
// request can fail, or answer late, on demand. What it draws is smoke-lite.mjs's to check.
import test from "node:test";
import assert from "node:assert/strict";
import vm from "node:vm";
import { readFileSync } from "node:fs";

const SOURCE = readFileSync(new URL("./lite/app.js", import.meta.url), "utf8");
const SITES = [
  { id: "KTLX", city: "Norman", state: "OK", lat: 35.33, lon: -97.28 },
  { id: "KFWS", city: "Fort Worth", state: "TX", lat: 32.57, lon: -97.3 },
];
const settle = () => new Promise((r) => setTimeout(r, 20));
const ctx2d = () => new Proxy({}, { get: () => () => {}, set: () => true });

class El {
  children = [];
  style = {};
  on = {};
  classList = { add() {} };
  clientWidth = 800;
  clientHeight = 600;
  text = "";
  get textContent() { return this.text + this.children.map((c) => c.textContent ?? c).join(""); }
  set textContent(t) { this.text = String(t); this.children = []; }
  append(...c) { this.children.push(...c); }
  replaceChildren(...c) { this.text = ""; this.children = c; }
  addEventListener(type, f) { this.on[type] = f; }
  setAttribute() {}
  getAttribute() { return this.src; }
  remove() {}
  getContext() { return ctx2d(); }
}

/// The page, with `net(url)` for a network: it returns a body, a promise of one, or null to fail.
async function open(net, { now = Date.now() } = {}) {
  const els = {};
  const page = new El();
  const frames = []; // the bytes the viewer holds, as text
  const el = (id) => (els[id] ??= new El());
  const sandbox = {
    console: { error() {}, warn() {}, log() {} },
    URL, URLSearchParams, Uint8Array, Promise, Intl, encodeURIComponent,
    setTimeout: (f, ms) => setTimeout(f, ms).unref(), // the loop never stops by itself
    setInterval: () => 0, // the tests do the refreshing
    location: { search: "?site=KTLX", href: "https://app.test/lite/?site=KTLX" },
    history: { replaceState() {} },
    document: { getElementById: el, createElement: () => new El(), addEventListener() {}, visibilityState: "visible" },
    Image: El,
    Option: El,
    addEventListener: (type, f) => (page.on[type] = f),
    Date: class extends Date {
      constructor(...a) { a.length ? super(...a) : super(sandbox.now); }
      static now() { return sandbox.now; }
    },
    now,
    __loader: { loadModule: async () => "module" },
    __glue: {
      default: async () => {},
      storm_text: () => null,
      Viewer: class {
        set_product() { frames.length = 0; }
        clear_frames() { frames.length = 0; }
        frame_count() { return frames.length; }
        add_frame(b) { return !!frames.push(Buffer.from(b).toString()); }
        set_view() {}
        render() {}
      },
    },
    fetch: async (url) => {
      if (url === "./sites.json") return { json: async () => SITES };
      const body = await net(decodeURIComponent(url));
      if (body === null) throw new TypeError("Failed to fetch");
      return { ok: true, text: async () => body, json: async () => JSON.parse(body), arrayBuffer: async () => Buffer.from(body) };
    },
  };
  const source = SOURCE.replace("import(globalThis.__liteGlue)", "globalThis.__glue")
    .replace('import("/boot-load.js")', "globalThis.__loader");
  vm.runInNewContext(source, sandbox);
  await settle();
  return {
    frames,
    time: () => el("time").textContent,
    warns: () => el("warns").textContent,
    pick: (id) => el("site").on.change({ target: { value: id } }),
    press: (id) => el(id).on.click(),
    online: async () => { page.on.online(); await settle(); },
    later: (min) => (sandbox.now += min * 60000),
  };
}

// A bucket listing of two scans, five and ten minutes old, for whatever the prefix asks.
const listing = (url, ages = [10, 5]) => {
  const [, day, prefix] = /prefix=((\w+?_\w+?)_\w+)/.exec(url);
  const at = (min) => new Date(Date.now() - min * 60000).toISOString().slice(0, 19).replace(/[-T:]/g, "_");
  return ages.map((m) => `${prefix}_${at(m)}`).filter((k) => k.startsWith(day)).map((k) => `<Key>${k}</Key>`).join("");
};
const warning = (minutesLeft) => JSON.stringify({
  features: [{
    geometry: { type: "Polygon", coordinates: [[[-97.5, 35.2], [-97.1, 35.2], [-97.1, 35.5], [-97.5, 35.2]]] },
    properties: { event: "Tornado Warning", expires: new Date(Date.now() + minutesLeft * 60000).toISOString() },
  }],
});
const NONE = JSON.stringify({ features: [] });
const working = (alerts = NONE) => (url) =>
  url.includes("alerts") ? alerts : url.includes("list-type") ? listing(url) : url.split("/").pop();

test("a quiet place and an unreachable warning service do not look alike", async () => {
  const quiet = await open(working());
  assert.match(quiet.warns(), /^No .* warnings here$/);
  const cut = await open((url) => (url.includes("alerts") ? null : working()(url)));
  assert.equal(cut.warns(), "Warnings unavailable");
});

test("warnings kept through an outage say so, and leave when they end", async () => {
  let up = true;
  const p = await open((url) => (up ? working(warning(30))(url) : null));
  assert.equal(p.warns(), "1 Tornado");
  up = false;
  await p.online();
  assert.match(p.warns(), /^1 Tornado \(as of .*, not updating\)$/);
  p.later(31);
  await p.online();
  assert.doesNotMatch(p.warns(), /Tornado/);
  assert.match(p.warns(), /not updating/);
});

test("an outage keeps the loop, says there is no answer, and gives its age", async () => {
  let up = true;
  const p = await open((url) => (up ? working()(url) : null));
  assert.match(p.time(), /· \d\/2$/);
  up = false;
  p.later(40);
  await p.online();
  assert.equal(p.frames.length, 2);
  assert.match(p.time(), /newest is 45 min old · no answer from the radar server/);
});

test("a loop still arriving is not called old for its oldest scan", async () => {
  const slow = [];
  const p = await open(async (url) => {
    if (/N0B_\d+/.test(url) && !url.includes("list-type") && slow.push(0) > 1) await new Promise(() => {});
    return url.includes("prefix=TLX_N0B") ? listing(url, [28, 5]) : working()(url);
  });
  assert.equal(p.frames.length, 1);
  assert.doesNotMatch(p.time(), /old/);
});

test("no answer is not the same as no scans", async () => {
  const down = await open(() => null);
  assert.equal(down.time(), "No answer from the radar server, retrying");
  const empty = await open((url) => (url.includes("alerts") ? NONE : ""));
  assert.equal(empty.time(), "No recent scans from KTLX");
});

test("another product picked mid-load never holds the first one's scans", async () => {
  const slow = [];
  const p = await open(async (url) => {
    if (/N0B_\d+/.test(url) && !url.includes("list-type")) await new Promise((r) => slow.push(r));
    return working()(url);
  });
  assert.equal(p.frames.length, 0);
  p.press("vel");
  await settle();
  slow.forEach((r) => r());
  await settle();
  assert.equal(p.frames.length, 2);
  assert.ok(p.frames.every((k) => k.startsWith("TLX_N0G")), p.frames.join());
  // And back again, whose bytes are already held.
  p.press("ref");
  await settle();
  slow.forEach((r) => r());
  await settle();
  assert.equal(p.frames.length, 2);
  assert.ok(p.frames.every((k) => k.startsWith("TLX_N0B")), p.frames.join());
});

test("another radar picked mid-load is loaded at once", async () => {
  const slow = [];
  const p = await open(async (url) => {
    if (/TLX_N0B_\d+/.test(url) && !url.includes("list-type")) await new Promise((r) => slow.push(r));
    return working()(url);
  });
  p.pick("KFWS");
  await settle();
  slow.forEach((r) => r());
  await settle();
  assert.equal(p.frames.length, 2);
  assert.ok(p.frames.every((k) => k.startsWith("FWS_N0B")), p.frames.join());
});
