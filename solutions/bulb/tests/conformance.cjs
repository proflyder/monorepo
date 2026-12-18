const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const here = path.join(__dirname, "fixtures");
const columns = [2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 44, 46, 48, 49, 50, 52, 53, 54, 56, 57, 58, 63];
const every = 5;
const tolerance = 2e-3;
const wasmFile = process.argv[2] || path.join(__dirname, "..", "target", "wasm32-unknown-unknown", "release", "bulb.wasm");

function engine() {
  const w = new WebAssembly.Instance(new WebAssembly.Module(fs.readFileSync(wasmFile))).exports;
  const floats = (ptr, n) => new Float32Array(w.memory.buffer, ptr, n);
  const bytes = (ptr, n) => new Uint8Array(w.memory.buffer, ptr, n);
  return {w, floats, bytes};
}

function run(name) {
  const {w, floats, bytes} = engine();
  w.reset();
  const rows = [];
  let tick = 0;
  for (const line of fs.readFileSync(path.join(here, name + ".txt"), "utf8").split("\n").filter(Boolean)) {
    const [head, ...rest] = line.split(" ");
    if (head === "track") {
      const [playing, loudness, ...key] = rest;
      const encoded = new TextEncoder().encode(key.join(" "));
      bytes(w.bytes_input(encoded.length), encoded.length).set(encoded);
      w.set_track(playing === "1", Number(loudness));
      continue;
    }
    const step = {
      f: () => {
        floats(w.features(), 10).set(rest.map(Number));
        w.push_frame(1);
      },
      g: () => w.gap(),
      s: () => {
        floats(w.spectrum_input(), 128).set(rest.map(Number));
        w.spectrum();
        w.step(1);
      },
      t: () => w.step(1)
    }[head];
    step();
    tick += 1;
    if (tick % every === 0) {
      const u = floats(w.sample(tick * 10000 * 1e-6, 1, false), 64);
      rows.push(columns.map(i => u[i]));
    }
  }
  return rows;
}

for (const name of ["station", "spectrum"]) {
  const golden = fs.readFileSync(path.join(here, name + ".golden"), "utf8").split("\n").filter(Boolean).map(l => l.split(" ").map(Number));
  const rows = run(name);
  assert.equal(rows.length, golden.length, name + " rows");
  let worst = 0;
  rows.forEach((row, i) => row.forEach((value, c) => {
    const error = Math.abs(value - golden[i][c]);
    worst = Math.max(worst, error);
    assert.ok(error <= tolerance, `${name} row ${i} column ${columns[c]}: golden ${golden[i][c]} got ${value}`);
  }));
  console.log(`${name}: ${rows.length} rows match golden through wasm, max error ${worst.toExponential(2)}`);
}
