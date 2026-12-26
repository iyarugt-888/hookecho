// `node --test web/wasm-rest.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { digest, makeRest, NOT_LOADED } from "./wasm-rest.js";

// wasm-split's two halves of: first(x) = later(x, 5) + 1; later(x, y) = x * y, writing 7 to memory.
const bytes = (b64) => Uint8Array.from(Buffer.from(b64, "base64"));
const FIRST = bytes("AGFzbQEAAAABDAJgAn9+AX9gAX8BfwIaARRwbGFjZWhvbGRlci5kZWZlcnJlZAEwAAADAgEBBAgCcAEBAXAAAQUDAQABBxcDBm1lbW9yeQIABWZpcnN0AAECJWEBAQkPAgBBAAsBAQIBQQALAAEAChABDgAgAEIFQQARAAFBAWoL");
const REST = bytes("AGFzbQEAAAABBwFgAn9+AX8CIgIHcHJpbWFyeQZtZW1vcnkCAAEHcHJpbWFyeQIlYQFwAAEDAgEACQcBAEEACwEAChEBDwBBAEEHNgIAIAAgAadsCw==");

const sha = (b) => createHash("sha256").update(b).digest("hex").slice(0, 8);

function app(read, { ask, url = "/rest.wasm" } = {}) {
  const log = [];
  const rest = makeRest(url, { read, ask, log: (...m) => log.push(m.join(" ")) });
  const { exports } = new WebAssembly.Instance(new WebAssembly.Module(FIRST), {
    "placeholder.deferred": rest.standIns,
  });
  rest.started(exports);
  return { rest, exports, log };
}

test("the second file takes over from the stand-ins", async () => {
  const { rest, exports } = app(() => assert.fail("must not be read on the spot"));
  assert.ok(!rest.ready);
  await rest.fetch(async () => new WebAssembly.Module(REST));
  assert.ok(rest.ready);
  assert.equal(exports.first(4), 21);
  assert.equal(new Uint8Array(exports.memory.buffer)[0], 7, "one memory for both");
});

test("a call that comes first loads the file once and gets its answer", () => {
  let reads = 0;
  const { exports } = app(() => (reads++, REST));
  assert.equal(exports.first(4), 21);
  assert.equal(exports.first(5), 26);
  assert.equal(reads, 1);
});

test("a call with no network says what is wrong, and works once there is one", () => {
  let online = false;
  const { exports } = app(() => {
    if (!online) throw new Error("offline");
    return REST;
  });
  assert.throws(() => exports.first(4), (e) => e.message.includes(NOT_LOADED) && e.message.includes("offline"));
  online = true;
  assert.equal(exports.first(4), 21);
});

test("a failed download is tried again, more and more slowly", async () => {
  const { rest, exports } = app();
  const waits = [];
  let tries = 0;
  await rest.fetch(async () => {
    if (++tries < 4) throw new Error("cut off");
    return new WebAssembly.Module(REST);
  }, { wait: async (ms) => waits.push(ms) });
  assert.deepEqual(waits, [2000, 4000, 8000]);
  assert.equal(exports.first(1), 6);
});

test("a build in one file needs nothing", async () => {
  const rest = makeRest(null);
  rest.started({});
  await rest.fetch(() => assert.fail("nothing to load"));
  assert.ok(rest.ready);
});

test("the digest is SHA-256's", () => {
  for (const n of [0, 1, 55, 56, 63, 64, 65, 119, 120, 128, 1000, 100_003]) {
    const b = randomBytes(n);
    assert.equal(digest(new Uint8Array(b)), sha(b), `${n} bytes`);
  }
  // A view into a larger buffer, as a download may be.
  const b = new Uint8Array(randomBytes(300));
  assert.equal(digest(b.subarray(7, 207)), sha(b.slice(7, 207)));
});

test("a failed call is held and tried again until it works, and keeps its state", () => {
  const asked = [];
  let online = false;
  const { exports } = app(() => {
    if (!online) throw new Error("HTTP 404");
    return REST;
  }, { ask: (why) => { asked.push(why); online = asked.length === 3; return true; } });
  // The same call returns the answer it was made for: nothing above it was unwound.
  assert.equal(exports.first(4), 21);
  assert.deepEqual(asked, ["HTTP 404", "HTTP 404", "HTTP 404"]);
});

test("a file that is not the one named is refused, though it would run", () => {
  const url = `/dist/hookecho_rest-${sha(REST)}.wasm`;
  const other = Uint8Array.from(REST);
  other[other.indexOf(0x6c, other.length - 6)] = 0x6a; // times becomes plus: valid, and wrong
  assert.ok(WebAssembly.validate(other));
  const tries = [];
  const read = (_, attempt) => (tries.push(attempt), attempt ? REST : other);
  const { exports } = app(read, { url, ask: () => assert.fail("the second copy was good") });
  assert.equal(exports.first(4), 21);
  assert.deepEqual(tries, [0, 1], "tried again by itself, past the damaged copy");
});
