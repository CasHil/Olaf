// Times the two builds of olaf.wasm (C and Rust) in node, through the loader
// the demos use (targets/wasm/js/olaf_wasm.js), fed 128 samples at a time
// like an AudioWorklet. Both must report the same matches. Prints JSON.
//
//   node rust/bench/full/wasm_bench.mjs C.wasm RUST.wasm RUNS AUDIO.raw...
//
// Each run instantiates a fresh module per file and feeds the whole file.
// The runs alternate between the two modules so drift hits both alike.
// SPDX-License-Identifier: MIT
import { readFileSync } from "node:fs";
import { performance } from "node:perf_hooks";
import { instantiateOlaf } from "../../../targets/wasm/js/olaf_wasm.js";

const [cPath, rustPath, runsArg, ...inputs] = process.argv.slice(2);
const runs = Number(runsArg);
if (!inputs.length || !(runs > 0)) {
	console.error("usage: wasm_bench.mjs C.wasm RUST.wasm RUNS AUDIO.raw...");
	process.exit(2);
}
const modules = { C: readFileSync(cPath), Rust: readFileSync(rustPath) };
const audio = inputs.map((path) => {
	const raw = readFileSync(path);
	return new Float32Array(raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.byteLength - (raw.byteLength % 4)));
});
const seconds = audio.reduce((sum, a) => sum + a.length, 0) / 16000;

async function pass(wasm) {
	const matches = [];
	let elapsed = 0;
	for (const samples of audio) {
		const olaf = await instantiateOlaf(wasm, { onMatch: (m) => matches.push(JSON.stringify(m)) });
		const start = performance.now();
		for (let offset = 0; offset < samples.length; offset += 128) olaf.match(samples.subarray(offset, offset + 128));
		elapsed += performance.now() - start;
	}
	return { elapsed: elapsed / 1000, matches };
}

const times = { C: [], Rust: [] };
let reference = null;
for (let run = -1; run < runs; run++) {
	for (const name of run % 2 ? ["C", "Rust"] : ["Rust", "C"]) {
		const { elapsed, matches } = await pass(modules[name]);
		const key = matches.join("\n");
		if (reference === null) reference = key;
		else if (key !== reference) {
			console.error(`${name}: different matches`);
			process.exit(1);
		}
		if (run >= 0) times[name].push(elapsed); // run -1 is the warm-up
	}
}
console.log(JSON.stringify({ audio_seconds: seconds, piece: 128, node: process.version, times, matches: reference.split("\n").filter(Boolean).length }, null, 1));
