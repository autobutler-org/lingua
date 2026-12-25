// Runs a module that `lingua build --target wasm32` wrote: node wasm/run.mjs lingua-out.wasm
// Prints what a native binary prints to stderr, and exits 1 after an exception or a fault.

import { readFileSync, writeFileSync } from "node:fs";

const path = process.argv[2];
if (path === undefined || path === "-h" || path === "--help") {
  console.error(
    "usage: node wasm/run.mjs <lingua-out.wasm>\nbuild one with `lingua build --target wasm32 FILE.lf`",
  );
  process.exit(path === undefined ? 2 : 0);
}

let memory;
let faulted = false;
// An address past 2 GiB arrives as a negative i32
const bytes = (ptr, len) => new Uint8Array(memory.buffer, ptr >>> 0, len >>> 0);
const env = {
  log(ptr, len) {
    writeFileSync(2, Buffer.concat([bytes(ptr, len), Buffer.from("\n")]));
  },
  fault(ptr, len) {
    faulted = true;
    writeFileSync(2, bytes(ptr, len));
  },
  clock_now: () => BigInt(Math.floor(Date.now() / 1000)),
};

const module = new WebAssembly.Module(readFileSync(path));
const { exports } = new WebAssembly.Instance(module, { env });
memory = exports.memory;
try {
  exports.main();
} catch (err) {
  // `env.fault` returned, and the module then trapped
  if (!faulted) throw err;
  process.exitCode = 1;
}
