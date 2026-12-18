// Runs two builds of olaf.wasm (C and Rust) through the loader the demos use
// (targets/wasm/js/olaf_wasm.js) and checks that they make the same calls:
// every match, spectrum and event point callback, in the same order, with
// the same bits, and the same block index from every feed.
//
//   node rust/wasm/compare.mjs C.wasm RUST.wasm AUDIO.raw...
//
// AUDIO.raw is mono 32-bit float at 16 kHz. Each file is fed in pieces of
// several sizes (128 samples like an AudioWorklet, 1, 1000, 4096 and more
// than the loader's 4096-sample buffer, and random sizes), with and without
// the visualisation callbacks. Prints one line per difference and a summary;
// exits 1 on any difference.
// SPDX-License-Identifier: AGPL-3.0-or-later OR MIT
import { readFileSync } from "node:fs";
import { basename } from "node:path";
import { instantiateOlaf } from "../../targets/wasm/js/olaf_wasm.js";

const [cPath, rustPath, ...inputs] = process.argv.slice(2);
if (!rustPath || inputs.length === 0) {
	console.error("usage: compare.mjs C.wasm RUST.wasm AUDIO.raw...");
	process.exit(2);
}
const modules = { c: readFileSync(cPath), rust: readFileSync(rustPath) };

const bits = new DataView(new ArrayBuffer(8));
const f32 = (x) => (bits.setFloat32(0, x, true), bits.getUint32(0, true).toString(16));
const f64 = (x) => (bits.setFloat64(0, x, true), bits.getBigUint64(0, true).toString(16));

// FNV-1a over the bytes of a spectrum.
function digest(floats) {
	const bytes = new Uint8Array(floats.buffer, floats.byteOffset, floats.byteLength);
	let h = 0x811c9dc5;
	for (const b of bytes) h = Math.imul(h ^ b, 0x01000193) >>> 0;
	return h.toString(16);
}

// Small deterministic generator for the random piece sizes.
function sizes(seed) {
	return () => {
		seed = (seed * 1664525 + 1013904223) >>> 0;
		return 1 + (seed % 9000);
	};
}

async function trace(wasm, samples, piece, visualize) {
	const out = [];
	const olaf = await instantiateOlaf(wasm, {
		onMatch: (m) => out.push(`match ${m.match_count} ${f64(m.query_time_start)} ${f64(m.query_time_stop)} ` +
			`${JSON.stringify(m.match_name)} ${m.match_id} ${f64(m.reference_time_start)} ${f64(m.reference_time_stop)}`),
		onSpectrum: visualize ? (block, magnitudes) => out.push(`spectrum ${block} ${magnitudes.length} ${digest(magnitudes)}`) : null,
		onEventPoint: visualize ? (ep) => out.push(`ep ${ep.time_index} ${ep.frequency_bin} ${f64(ep.magnitude)}`) : null,
	});
	out.push(`grid ${JSON.stringify(olaf.grid)}`);
	const next = typeof piece === "function" ? piece : () => piece;
	for (let offset = 0; offset < samples.length;) {
		const n = Math.min(next(), samples.length - offset);
		out.push(`block ${olaf.match(samples.subarray(offset, offset + n))}`);
		offset += n;
	}
	return out;
}

let cases = 0;
let failed = 0;
let calls = 0;
let found = 0;
for (const input of inputs) {
	const raw = readFileSync(input);
	const samples = new Float32Array(raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.byteLength - raw.byteLength % 4));
	const runs = [[128, true], [4096, false], [5000, true], ["random", true]];
	// One sample per call is slow in node: only for short inputs.
	if (samples.length <= 16000 * 30) runs.push([1, true], [1000, false]);
	for (const [piece, visualize] of runs) {
		const make = () => (piece === "random" ? sizes(samples.length) : piece);
		const c = await trace(modules.c, samples, make(), visualize);
		const rust = await trace(modules.rust, samples, make(), visualize);
		cases++;
		calls += c.length;
		found += c.filter((line) => line.startsWith("match ") && !line.startsWith("match 0 ")).length;
		const at = c.findIndex((line, i) => line !== rust[i]);
		if (at !== -1 || c.length !== rust.length) {
			failed++;
			const i = at === -1 ? Math.min(c.length, rust.length) : at;
			console.log(`DIFF ${basename(input)} piece=${piece} visualize=${visualize} at call ${i}:\n  c:    ${c[i]}\n  rust: ${rust[i]}`);
		}
	}
}
console.log(failed === 0
	? `wasm: all ${cases} cases identical (${calls} calls compared, ${found} of them non-empty matches)`
	: `wasm: ${failed} of ${cases} cases differ`);
process.exit(failed === 0 ? 0 : 1);
