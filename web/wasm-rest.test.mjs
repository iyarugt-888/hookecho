// `node --test web/wasm-rest.test.mjs`
import test from "node:test";
import assert from "node:assert/strict";
import { makeRest, NOT_LOADED } from "./wasm-rest.js";

// wasm-split's two halves of: first(x) = later(x, 5) + 1; later(x, y) = x * y, writing 7 to memory.
const bytes = (b64) => Uint8Array.from(Buffer.from(b64, "base64"));
const FIRST = bytes("AGFzbQEAAAABDAJgAn9+AX9gAX8BfwIaARRwbGFjZWhvbGRlci5kZWZlcnJlZAEwAAADAgEBBAgCcAEBAXAAAQUDAQABBxcDBm1lbW9yeQIABWZpcnN0AAECJWEBAQkPAgBBAAsBAQIBQQALAAEAChABDgAgAEIFQQARAAFBAWoL");
const REST = bytes("AGFzbQEAAAABBwFgAn9+AX8CIgIHcHJpbWFyeQZtZW1vcnkCAAEHcHJpbWFyeQIlYQFwAAEDAgEACQcBAEEACwEAChEBDwBBAEEHNgIAIAAgAadsCw==");

function app(read) {
  const log = [];
  const rest = makeRest("/rest.wasm", { read, log: (...m) => log.push(m.join(" ")) });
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
