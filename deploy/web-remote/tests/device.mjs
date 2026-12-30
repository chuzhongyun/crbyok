import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import {
  initSync,
  AccountDevice,
  signing_public,
  generate_identity,
} from "../../../apps/web-remote/src/connection/generated/remote_crypto.js";
initSync({
  module: readFileSync(
    "apps/web-remote/src/connection/generated/remote_crypto_bg.wasm",
  ),
});
const [kit, signature] = readFileSync(0, "utf8")
  .trim()
  .split("\n")
  .map((hex) => new Uint8Array(Buffer.from(hex, "hex")));
const seed = (n) => new Uint8Array(32).fill(n);
const id = (n) => new Uint8Array(16).fill(n);
const root = signing_public(seed(2));
const desktop = new AccountDevice(
  id(1),
  1n,
  root,
  true,
  id(3),
  seed(4),
  signing_public(seed(5)),
);
assert(desktop.verify(signature));
for (const v of [6, 7]) {
  const noise = generate_identity();
  const signing = signing_public(seed(v));
  const device = new AccountDevice(
    id(1),
    1n,
    root,
    false,
    id(v),
    noise.slice(32),
    signing,
  );
  const proof = device.register_browser(kit, noise.slice(0, 32), seed(v));
  assert(device.verify(proof));
  assert(!device.verify(signature));
  assert(!desktop.verify(proof));
  assert.throws(() => device.register_browser(kit, seed(99), seed(v)));
  assert.throws(() =>
    device.register_browser(kit, noise.slice(0, 32), seed(99)),
  );
  const response = device.respond(seed(v), seed(8));
  assert(device.verify_response(seed(8), response));
  assert(!device.verify_response(seed(9), response));
  assert.notDeepEqual(
    device.prologue(desktop, id(10), 1n),
    device.prologue(desktop, id(10), 2n),
  );
  device.free();
}
desktop.free();
console.log("Rust and WASM device proof vectors passed");
