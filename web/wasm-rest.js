// The second half of the app's wasm.
//
// scripts/web/split.py leaves the functions that starting, live radar and warnings do not need out
// of the first file. In their place that file calls stand-ins, imported from here by number. Once
// the second file is instantiated it writes the real functions over the stand-ins in a shared
// table, and nothing here is called again.
//
// A call can come before that, from someone quick or on a slow line. The stand-in then loads the
// file on the spot, which freezes the page for as long as it takes: wasm cannot wait for a promise
// in the middle of a call. Used by the page and by the decode worker, each for its own instance.
//
// If that download fails, throwing would leave the app half way through a call, dead, and take the
// open case with it. The page passes `ask`, which holds the app where it is until the person says
// to try again.

export const NOT_LOADED = "a part of HookEcho has not been downloaded";

/// A synchronous download. Pages may not ask for an ArrayBuffer this way, so it comes as text.
/// Tries after the first carry a query, which neither the service worker's copy nor the browser's
/// answers: either may be what was damaged.
function readNow(url, attempt) {
  const req = new XMLHttpRequest();
  req.open("GET", attempt ? `${url}?again=${Date.now()}` : url, false);
  req.overrideMimeType("text/plain; charset=x-user-defined");
  try {
    req.send();
  } catch {
    throw new Error("no connection, or it was cut");
  }
  if (req.status !== 200) throw new Error(`HTTP ${req.status}`);
  return Uint8Array.from(req.responseText, (c) => c.charCodeAt(0));
}

// SHA-256's constants: the first 32 bits of the fractions of the cube roots of the first 64 primes.
const K = [];
for (let n = 2, primes = []; primes.length < 64; n++) {
  if (primes.some((p) => n % p === 0)) continue;
  primes.push(n);
  K.push(((Math.cbrt(n) % 1) * 2 ** 32) | 0);
}

/// The first four bytes of the SHA-256 of `bytes`, as build.sh puts them in a file's name. The
/// browser's own digest answers with a promise, which a call from wasm cannot wait for.
export function digest(bytes) {
  const h = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
  const whole = bytes.length & ~63;
  // The last bytes, a one bit, zeros, and the length in bits.
  const end = new Uint8Array(bytes.length - whole < 56 ? 64 : 128);
  end.set(bytes.subarray(whole));
  end[bytes.length - whole] = 0x80;
  new DataView(end.buffer).setBigUint64(end.length - 8, BigInt(bytes.length) * 8n);
  const w = new Int32Array(64);
  const turn = (x, n) => (x >>> n) | (x << (32 - n));
  const blocks = (from, upTo) => {
    const view = new DataView(from.buffer, from.byteOffset, from.byteLength);
    for (let at = 0; at < upTo; at += 64) {
      for (let i = 0; i < 16; i++) w[i] = view.getInt32(at + i * 4);
      for (let i = 16; i < 64; i++) {
        const [x, y] = [w[i - 15], w[i - 2]];
        const s0 = turn(x, 7) ^ turn(x, 18) ^ (x >>> 3);
        const s1 = turn(y, 17) ^ turn(y, 19) ^ (y >>> 10);
        w[i] = (w[i - 16] + s0 + w[i - 7] + s1) | 0;
      }
      let [a, b, c, d, e, f, g, z] = h;
      for (let i = 0; i < 64; i++) {
        const s1 = turn(e, 6) ^ turn(e, 11) ^ turn(e, 25);
        const t1 = (z + s1 + ((e & f) ^ (~e & g)) + K[i] + w[i]) | 0;
        const s0 = turn(a, 2) ^ turn(a, 13) ^ turn(a, 22);
        const t2 = (s0 + ((a & b) ^ (a & c) ^ (b & c))) | 0;
        z = g; g = f; f = e; e = (d + t1) | 0;
        d = c; c = b; b = a; a = (t1 + t2) | 0;
      }
      [a, b, c, d, e, f, g, z].forEach((v, i) => (h[i] = (h[i] + v) | 0));
    }
  };
  blocks(bytes, whole);
  blocks(end, end.length);
  return (h[0] >>> 0).toString(16).padStart(8, "0");
}

/// `ms`, or less if the network comes back.
const pauseOrOnline = (ms) => new Promise((done) => {
  const timer = setTimeout(done, ms);
  globalThis.addEventListener?.("online", () => { clearTimeout(timer); done(); }, { once: true });
});

/// `url` is the second file, or null when the build was not split. `ask(why)` says whether to try
/// a failed download again, and must not return before it knows.
export function makeRest(url, { read = readNow, log = console.warn, ask = () => false } = {}) {
  let primary = null;
  let table = null;
  let ready = !url;
  const named = (/-([0-9a-f]{8})\.wasm$/.exec(url ?? "") || [])[1];

  const now = (index) => {
    log(`loading the rest of the app early, for function ${index}`);
    for (let attempt = 0; ; attempt++) {
      try {
        const bytes = read(url, attempt);
        // Another build's file can fit these tables and hold other functions in the same places.
        if (named && digest(bytes) !== named) throw new Error("the file is damaged or from another version");
        new WebAssembly.Instance(new WebAssembly.Module(bytes), { primary });
        ready = true;
        return;
      } catch (e) {
        const why = (e && e.message) || String(e);
        log("the rest of the app:", why);
        // Once more by itself: a damaged copy on this machine is the likeliest, and costs no one
        // a question.
        if (attempt > 0 && !ask(why)) throw new Error(`${NOT_LOADED} (${why})`);
      }
    }
  };

  const rest = {
    /// What the first file imports, looked up by name as it is instantiated.
    standIns: new Proxy({}, {
      get: (_, index) => (...args) => {
        if (!ready) now(index);
        return table.get(Number(index))(...args);
      },
    }),
    /// The first file runs: `exports` are its exports.
    started(exports) {
      primary = exports;
      // The last of the two tables scripts/web/split.py checks for.
      table = Object.entries(exports)
        .filter(([name, it]) => name.startsWith("%") && it instanceof WebAssembly.Table)
        .at(-1)?.[1];
      if (!table) ready = true; // not split after all
    },
    /// For the recording in scripts/web/shell-check.mjs.
    get exports() {
      return primary;
    },
    get ready() {
      return ready;
    },
    /// Put a compiled second file to work.
    async install(module) {
      if (ready) return;
      await WebAssembly.instantiate(module, { primary });
      ready = true;
    },
    /// Download and install it, for as long as it takes: `load()` gives the compiled module.
    async fetch(load, { wait = pauseOrOnline } = {}) {
      for (let pause = 2000; !ready; pause = Math.min(pause * 2, 60000)) {
        try {
          const module = await load();
          await rest.install(module);
          return module;
        } catch (e) {
          log("the rest of the app:", e);
          await wait(pause);
        }
      }
      return null;
    },
  };
  return rest;
}
