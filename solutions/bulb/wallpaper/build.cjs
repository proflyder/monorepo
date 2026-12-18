const fs = require("node:fs");
const path = require("node:path");
const zlib = require("node:zlib");
const {execFileSync} = require("node:child_process");

const here = __dirname;
const root = path.resolve(here, "..");
const args = process.argv.slice(2);
const option = name => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};
const out = path.resolve(option("--out") || path.join(root, "dist", "wallpaper"));
const read = file => fs.readFileSync(path.join(root, file), "utf8");

function wasmPath() {
  const given = option("--wasm");
  if (given) return path.resolve(given);
  const target = path.join(root, "target");
  execFileSync("cargo", ["build", "--locked", "--release", "--target", "wasm32-unknown-unknown", "--target-dir", target, "-p", "bulb", "--config", "profile.release.debug=false", "--config", "profile.release.strip=true"], {cwd: root, stdio: "inherit"});
  return path.join(target, "wasm32-unknown-unknown", "release", "bulb.wasm");
}

function crcTable() {
  return Array.from({length: 256}, (_, n) => {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    return c >>> 0;
  });
}
const table = crcTable();
const crc32 = data => (data.reduce((c, b) => table[(c ^ b) & 0xff] ^ (c >>> 8), 0xffffffff) ^ 0xffffffff) >>> 0;

function zip(entries) {
  const locals = [];
  const centrals = [];
  let offset = 0;
  const dosDate = (1 << 5) | 1;
  for (const [name, content] of entries) {
    const nameBytes = Buffer.from(name, "utf8");
    const data = zlib.deflateRawSync(content, {level: 9});
    const crc = crc32(content);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0x0800, 6);
    local.writeUInt16LE(8, 8);
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(dosDate, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(content.length, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    locals.push(local, nameBytes, data);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt16LE(8, 10);
    central.writeUInt16LE(0, 12);
    central.writeUInt16LE(dosDate, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(data.length, 20);
    central.writeUInt32LE(content.length, 24);
    central.writeUInt16LE(nameBytes.length, 28);
    central.writeUInt32LE(offset, 42);
    centrals.push(central, nameBytes);
    offset += local.length + nameBytes.length + data.length;
  }
  const directory = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, directory, end]);
}

const shaders = "android/src/main/assets/bulb/";
const assets = {
  wasm: fs.readFileSync(wasmPath()).toString("base64"),
  vert: read(shaders + "tide.vert"),
  frag: read(shaders + "tide.frag"),
  spillVert: read(shaders + "spill.vert"),
  spillFrag: read(shaders + "spill.frag")
};
const bundle = ["const ASSETS=" + JSON.stringify(assets), read("web/engine.js"), read("wallpaper/hud.js"), read("wallpaper/wallpaper.js")].join(";\n");
const page = read("wallpaper/index.html").replace("/*BUNDLE*/", () => bundle.replace(/<\/script/gi, "<\\/script"));
const project = read("wallpaper/project.json");
const preview = fs.readFileSync(path.join(root, "wallpaper", "preview.jpg"));
fs.mkdirSync(out, {recursive: true});
fs.writeFileSync(path.join(out, "index.html"), page);
fs.writeFileSync(path.join(out, "project.json"), project);
fs.writeFileSync(path.join(out, "preview.jpg"), preview);
const archive = zip([["Bulb/index.html", Buffer.from(page)], ["Bulb/project.json", Buffer.from(project)], ["Bulb/preview.jpg", preview]]);
fs.writeFileSync(path.join(out, "Bulb-Wallpaper.zip"), archive);
for (const name of ["index.html", "project.json", "preview.jpg", "Bulb-Wallpaper.zip"]) {
  const bytes = fs.readFileSync(path.join(out, name));
  console.log(name, bytes.length, require("node:crypto").createHash("sha256").update(bytes).digest("hex"));
}
