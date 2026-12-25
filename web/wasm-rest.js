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

export const NOT_LOADED = "a part of HookEcho has not been downloaded";

/// A synchronous download. Pages may not ask for an ArrayBuffer this way, so it comes as text.
function readNow(url) {
  const req = new XMLHttpRequest();
  req.open("GET", url, false);
  req.overrideMimeType("text/plain; charset=x-user-defined");
  req.send();
  if (req.status !== 200) throw new Error(`HTTP ${req.status}`);
  return Uint8Array.from(req.responseText, (c) => c.charCodeAt(0));
}

/// `url` is the second file, or null when the build was not split.
export function makeRest(url, { read = readNow, log = console.warn } = {}) {
  let primary = null;
  let table = null;
  let ready = !url;

  const now = (index) => {
    let bytes;
    try {
      log(`loading the rest of the app early, for function ${index}`);
      bytes = read(url);
    } catch (e) {
      throw new Error(`${NOT_LOADED} (${(e && e.message) || e})`);
    }
    new WebAssembly.Instance(new WebAssembly.Module(bytes), { primary });
    ready = true;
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
    async fetch(load, { wait = (ms) => new Promise((r) => setTimeout(r, ms)) } = {}) {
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
