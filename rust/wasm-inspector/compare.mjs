// Runs the C and the Rust inspector modules side by side and compares every
// import call they make, argument for argument (floats by bit pattern):
// the axis, each spectrum, peak and fingerprint of a reference and a query
// analysis, and the match result with its evidence, for all five presets.
//
//   node rust/wasm-inspector/compare.mjs C.wasm RUST.wasm REF.raw QUERY.raw...
//
// Each QUERY is matched against REF. Inputs are raw mono f32 at 16 kHz.
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

const [cPath, rustPath, refPath, ...queryPaths] = process.argv.slice(2);

async function load(path) {
  const module = await WebAssembly.compile(readFileSync(path));
  let wasm;
  const state = { hash: null, calls: 0, log: [], records: [] };
  const word = x => { state.hash.update(x); state.calls++; };
  const f64 = x => Buffer.from(new Float64Array([x]).buffer).toString("hex");
  const f32 = x => Buffer.from(new Float32Array([x]).buffer).toString("hex");
  const wasi = {
    environ_sizes_get(count, size) { const v = new DataView(wasm.memory.buffer); v.setUint32(count, 0, true); v.setUint32(size, 0, true); return 0; },
    environ_get: () => 0, fd_close: () => 0, fd_seek: () => 0,
    fd_write(_fd, vectors, count, written) {
      const v = new DataView(wasm.memory.buffer); let bytes = 0;
      for (let i = 0; i < count; ++i) bytes += v.getUint32(vectors + i * 8 + 4, true);
      v.setUint32(written, bytes, true); return 0;
    },
    proc_exit(code) { throw Error(`exit ${code}`); },
  };
  for (const entry of WebAssembly.Module.imports(module))
    if (entry.module === "wasi_snapshot_preview1" && !Object.hasOwn(wasi, entry.name)) wasi[entry.name] = () => 52;
  const env = {
    olaf_inspect_axis(hz, bins, rate, hop, exponent) {
      const v = new Float64Array(wasm.memory.buffer, hz, bins);
      word(`axis ${rate} ${hop} ${exponent} ${Array.from(v, f64).join(",")}\n`);
    },
    olaf_inspect_frame(frame, ptr, bins) {
      const v = new Float32Array(wasm.memory.buffer, ptr, bins);
      word(`frame ${frame} ${Buffer.from(v.buffer, v.byteOffset, v.byteLength).toString("hex")}\n`);
    },
    olaf_inspect_peak(frame, bin, power) { word(`peak ${frame} ${bin} ${f32(power)}\n`); },
    olaf_inspect_fingerprint(lo, hi, t1, f1, t2, f2, t3, f3) {
      word(`fp ${lo} ${hi} ${t1} ${f1} ${t2} ${f2} ${t3} ${f3}\n`);
      state.records.push(lo, hi, t1, state.records.length / 4);
    },
    olaf_inspect_result(offset, tf, pf, start, stop, count, score, ambiguous) {
      const line = `result ${[offset, tf, pf, start, stop].map(f64).join(" ")} ${count} ${f64(score)} ${ambiguous}`;
      word(line + "\n"); state.log.push(`${count} offset=${offset.toFixed(3)} tf=${tf.toFixed(4)} pf=${pf.toFixed(4)} score=${score.toFixed(3)}`);
    },
    olaf_inspect_evidence(q, r) { word(`evidence ${q} ${r}\n`); },
  };
  wasm = (await WebAssembly.instantiate(module, { env, wasi_snapshot_preview1: wasi })).exports;
  wasm._initialize();
  return { wasm, state };
}

function analyze({ wasm, state }, strategy, role, pcm) {
  state.records = [];
  const handle = wasm.olaf_inspect_create(strategy, role);
  if (!handle) throw Error("create failed");
  const chunk = 8192, input = wasm.malloc(chunk * 4);
  let ok = 1;
  for (let at = 0; at < pcm.length && ok; at += chunk) {
    const part = pcm.subarray(at, at + chunk);
    new Float32Array(wasm.memory.buffer, input, part.length).set(part);
    ok = wasm.olaf_inspect_feed(handle, input, part.length);
  }
  ok = ok && wasm.olaf_inspect_finish(handle);
  wasm.free(input);
  wasm.olaf_inspect_destroy(handle);
  state.hash.update(`status ${ok}\n`);
  return Uint32Array.from(state.records);
}

function match({ wasm, state }, strategy, reference, query) {
  const r = wasm.malloc(Math.max(4, reference.byteLength)), q = wasm.malloc(Math.max(4, query.byteLength));
  new Uint32Array(wasm.memory.buffer, r, reference.length).set(reference);
  new Uint32Array(wasm.memory.buffer, q, query.length).set(query);
  const result = wasm.olaf_inspect_match(strategy, r, reference.length / 4, q, query.length / 4);
  wasm.free(r); wasm.free(q);
  state.hash.update(`match ${result}\n`);
}

const read = p => { const b = readFileSync(p); return new Float32Array(b.buffer, b.byteOffset, b.byteLength >> 2); };
const modules = [await load(cPath), await load(rustPath)];
const reference = read(refPath);
let same = 0, different = 0;
for (const strategy of [0, 1, 2, 3, 4]) {
  for (const queryPath of queryPaths) {
    const query = read(queryPath);
    const digests = modules.map(m => {
      m.state.hash = createHash("sha256"); m.state.calls = 0; m.state.log = [];
      const ref = analyze(m, strategy, 0, reference);
      const q = analyze(m, strategy, 1, query);
      match(m, strategy, ref, q);
      return `${m.state.hash.digest("hex")} ${m.state.calls}`;
    });
    const name = queryPath.split("/").pop();
    if (digests[0] === digests[1]) same++; else different++;
    console.log(`${digests[0] === digests[1] ? "same" : "DIFFERENT"} strategy ${strategy} ${name}: ${digests[0].split(" ")[1]} calls, ${modules[0].state.log.join("; ") || "no match"}`);
  }
}
console.log(`${same} identical, ${different} different`);
process.exit(different ? 1 : 0);
