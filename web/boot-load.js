// Getting the wasm onto the page over a bad connection, and out of a damaged cache.
//
// Everything browser-shaped is injected, so `boot-load.test.mjs` can ask for a stalled download
// or a flipped byte without a browser.

const digestInName = (url) => (/-([0-9a-f]{8})\.[a-z0-9]+(?:[?#].*)?$/.exec(url) || [])[1] || null;

const hex = (sum) => [...sum.slice(0, 4)].map((b) => b.toString(16).padStart(2, "0")).join("");

/// Remove shell files whose bytes are not what their name promises, so the next request goes to
/// the network. Only damaged files go: offline, the rest is all the visitor has.
export async function dropDamaged({ caches = globalThis.caches, crypto = globalThis.crypto } = {}) {
  const dropped = [];
  // Neither exists on an insecure origin, where there is no service worker to have cached anything.
  if (!caches || !crypto?.subtle) return dropped;
  for (const key of await caches.keys()) {
    if (!key.startsWith("shell-")) continue;
    const cache = await caches.open(key);
    for (const req of await cache.keys()) {
      const want = digestInName(req.url);
      if (!want) continue;
      const body = await (await cache.match(req)).arrayBuffer();
      const sum = new Uint8Array(await crypto.subtle.digest("SHA-256", body));
      if (hex(sum) !== want) {
        await cache.delete(req);
        dropped.push(req.url);
      }
    }
  }
  return dropped;
}

/// Fetch and compile `url`. The limit is on silence, not on total time: a slow link that keeps
/// delivering is allowed to finish. A failed try drops damaged cached copies and goes past the
/// browser's own HTTP cache. A file with a digest in its name must match it.
export async function loadModule(url, {
  fetch = globalThis.fetch.bind(globalThis),
  compile = (res) => WebAssembly.compileStreaming(res),
  crypto = globalThis.crypto,
  repair = dropDamaged,
  stallMs = 30000,
  tries = 3,
  onProgress = () => {},
  log = console.warn,
} = {}) {
  let last;
  const want = crypto?.subtle ? digestInName(url) : null;
  for (let n = 0; n < tries; n++) {
    const abort = new AbortController();
    let timer;
    const alive = () => {
      clearTimeout(timer);
      timer = setTimeout(() => abort.abort(new Error("the download stalled")), stallMs);
    };
    try {
      if (n > 0) await repair().catch((e) => log("cache repair:", e));
      alive();
      const res = await fetch(url, { signal: abort.signal, cache: n > 0 ? "reload" : "default" });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      let bytes = 0;
      const kept = [];
      const counted = res.body.pipeThrough(new TransformStream({
        transform(chunk, out) {
          alive();
          onProgress((bytes += chunk.byteLength));
          if (want) kept.push(chunk.slice());
          out.enqueue(chunk);
        },
      }));
      // A fresh Response, so a host that serves .wasm with the wrong type still works.
      const out = await compile(new Response(counted, { headers: { "content-type": "application/wasm" } }));
      // A flipped byte in a constant, or a file another deploy left under this name, compiles too.
      if (want && hex(new Uint8Array(await crypto.subtle.digest("SHA-256", await new Blob(kept).arrayBuffer()))) !== want) {
        throw new Error("the file is damaged or from another version");
      }
      return out;
    } catch (e) {
      last = abort.signal.aborted ? abort.signal.reason : e;
      log(`wasm download, try ${n + 1} of ${tries}:`, last);
    } finally {
      clearTimeout(timer);
    }
  }
  throw last;
}
