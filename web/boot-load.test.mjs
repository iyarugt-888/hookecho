// `node --test web/boot-load.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { dropDamaged, loadModule } from "./boot-load.js";

const bytes = (s) => new TextEncoder().encode(s);
const quiet = { log: () => {}, repair: async () => [], stallMs: 40 };
const text = async (res) => new TextDecoder().decode(await res.arrayBuffer());

/// A body that delivers `chunks` `gap` ms apart, then either ends or goes silent.
function trickle(chunks, gap, signal, silent = false) {
  return new Response(new ReadableStream({
    async start(out) {
      signal.addEventListener("abort", () => { try { out.error(signal.reason); } catch {} });
      for (const c of chunks) {
        await new Promise((r) => setTimeout(r, gap));
        if (signal.aborted) return;
        out.enqueue(bytes(c));
      }
      if (!silent) out.close();
    },
  }));
}

test("a slow download that keeps moving outlives the stall limit", async () => {
  const seen = [];
  const out = await loadModule("/x.wasm", {
    ...quiet,
    fetch: async (_, { signal }) => trickle(["a", "b", "c", "d", "e"], 25, signal),
    compile: text,
    onProgress: (n) => seen.push(n),
  });
  assert.equal(out, "abcde");
  assert.deepEqual(seen, [1, 2, 3, 4, 5]);
});

test("a stalled download is cut and retried past the HTTP cache", async () => {
  const modes = [];
  const out = await loadModule("/x.wasm", {
    ...quiet,
    fetch: async (_, { signal, cache }) => {
      modes.push(cache);
      return trickle(["ok"], 1, signal, modes.length === 1);
    },
    compile: text,
  });
  assert.equal(out, "ok");
  assert.deepEqual(modes, ["default", "reload"]);
});

test("damaged bytes trigger a repair before the retry", async () => {
  let repairs = 0;
  let calls = 0;
  const out = await loadModule("/x.wasm", {
    ...quiet,
    repair: async () => { repairs++; },
    fetch: async (_, { signal }) => trickle([calls++ ? "good" : "bad"], 1, signal),
    compile: async (res) => {
      const t = await text(res);
      if (t === "bad") throw new Error("CompileError");
      return t;
    },
  });
  assert.equal(out, "good");
  assert.equal(repairs, 1);
});

test("a server that keeps failing is reported, not looped on", async () => {
  let calls = 0;
  await assert.rejects(
    loadModule("/x.wasm", {
      ...quiet, fetch: async () => { calls++; return new Response("", { status: 503 }); },
    }),
    /HTTP 503/,
  );
  assert.equal(calls, 3);
});

test("only files that do not match their name are dropped", async () => {
  const name = (body) => `https://h/dist/a-${createHash("sha256").update(body).digest("hex").slice(0, 8)}.js`;
  const store = new Map([[name("one"), "one"], [name("two"), "tw0"], ["https://h/", "<html>"]]);
  const tiles = new Map([["https://h/dist/t-00000000.js", "x"]]);
  const cache = (m) => ({
    keys: async () => [...m.keys()].map((url) => ({ url })),
    match: async ({ url }) => new Response(m.get(url)),
    delete: async ({ url }) => m.delete(url),
  });
  const caches = {
    keys: async () => ["shell-1", "tiles-v1"],
    open: async (k) => cache(k === "tiles-v1" ? tiles : store),
  };
  assert.deepEqual(await dropDamaged({ caches }), [name("two")]);
  assert.deepEqual([...store.keys()], [name("one"), "https://h/"]);
  assert.equal(tiles.size, 1);
  assert.deepEqual(await dropDamaged({ caches: undefined }), []);
});

test("a file that is not the one named is refused even if it compiles", async () => {
  const url = `/x-${createHash("sha256").update("good").digest("hex").slice(0, 8)}.wasm`;
  const modes = [];
  const load = (bodies) => loadModule(url, {
    ...quiet,
    fetch: async (_, { signal, cache }) => trickle([bodies[modes.push(cache) - 1]], 1, signal),
    compile: text,
  });
  assert.equal(await load(["evil", "good"]), "good");
  assert.deepEqual(modes, ["default", "reload"]);
  modes.length = 0;
  await assert.rejects(load(["evil", "evil", "evil"]), /another version/);
});
