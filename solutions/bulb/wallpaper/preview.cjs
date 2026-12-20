const fs = require("node:fs");
const path = require("node:path");
const {execFileSync} = require("node:child_process");

const root = path.resolve(__dirname, "..");
const built = path.join(root, "dist", "wallpaper");
const out = path.join(built, "preview");
const chrome = process.env.CHROME || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const fixture = fs.readFileSync(path.join(root, "tests", "fixtures", "spectrum.txt"), "utf8")
  .split("\n").filter(line => line.startsWith("s ")).map(line => line.slice(2).split(" ").map(Number));
const artwork = process.env.ARTWORK && fs.readFileSync(process.env.ARTWORK).toString("base64");
const page = fs.readFileSync(path.join(built, "index.html"), "utf8");
const hudFixture = name => JSON.parse(fs.readFileSync(path.join(root, "engine", "core", "testdata", "hud-" + name + ".json"), "utf8"));
const server = {serverurl: {value: "https://control.home.example"}, token: {value: "preview-token"}};
const hudStates = {healthy: hudFixture("healthy"), alerts: hudFixture("alerts"), offline: null};

function mock(options) {
  return `<script>
(() => {
  const frames = ${JSON.stringify(fixture)};
  const listeners = {};
  for (const name of ["Audio", "MediaProperties", "MediaPlayback", "MediaTimeline", "MediaThumbnail"]) {
    window["wallpaperRegister" + name + "Listener"] = callback => { listeners[name] = callback; };
  }
  const hud = ${JSON.stringify(options.hud === undefined ? undefined : hudStates[options.hud])};
  const fixedNow = new Date(2026, 11, 18, 21, 47, 12).getTime();
  const RealDate = Date;
  window.Date = class extends RealDate {
    constructor(...args) { super(...(args.length ? args : [fixedNow + performance.now()])); }
    static now() { return fixedNow + performance.now(); }
  };
  window.fetch = url => hud ? Promise.resolve({ok: true, status: 200, json: () => Promise.resolve(hud), url}) : Promise.reject(new TypeError("offline"));
  let frame = 0;
  addEventListener("load", () => {
    const props = ${JSON.stringify(options.properties)};
    window.wallpaperPropertyListener.applyUserProperties(props);
    listeners.MediaProperties({title: "Flower In A Hurricane", artist: "HONEYMOAN", albumTitle: ""});
    listeners.MediaPlayback({state: 1});
    listeners.MediaTimeline({position: 74, duration: 212});
    ${options.artwork ? `listeners.MediaThumbnail({thumbnail: "data:image/png;base64,${options.artwork}"});` : ""}
    setInterval(() => listeners.Audio(frames[frame++ % frames.length]), 1000 / 30);
  });
})();
</script>`;
}

const hudShots = [
  ["hud-healthy", {hud: "healthy", properties: {reflections: {value: true}, ...server}}],
  ["hud-alerts", {hud: "alerts", properties: {reflections: {value: true}, ...server}}],
  ["hud-offline", {hud: "offline", properties: {reflections: {value: true}, ...server}}],
  ["hud-bottom-corners", {hud: "alerts", properties: {reflections: {value: true}, hudcorner: {value: "br"}, clockcorner: {value: "bl"}, ...server}}],
  ["hud-only", {hud: "healthy", properties: {reflections: {value: true}, clock: {value: false}, hudcorner: {value: "tl"}, ...server}}],
  ["clock-only", {hud: "healthy", properties: {reflections: {value: true}, hud: {value: false}, clockcorner: {value: "tr"}, ...server}}],
  ["hud-unconfigured", {properties: {reflections: {value: true}}}]
];
const liveShots = [
  ["live-fallback", {properties: {reflections: {value: true}}}],
  ["live-cover", {properties: {reflections: {value: true}}, artwork}],
  ["live-no-reflections", {properties: {reflections: {value: false}}, artwork}],
  ["live-black-diagnostics", {properties: {blackbackground: {value: true}, diagnostics: {value: true}, reflections: {value: true}}, artwork}]
].filter(([, options]) => options.artwork !== undefined || !("artwork" in options));
const tileShots = [["tile", {properties: {reflections: {value: true}, hud: {value: false}, clock: {value: false}}}]];
const shots = process.env.TILE ? tileShots : process.env.HUD_ONLY ? hudShots : [...hudShots, ...liveShots];

fs.mkdirSync(out, {recursive: true});
for (const [name, options] of shots) {
  const html = path.join(out, name + ".html");
  fs.writeFileSync(html, page.replace("<head>", "<head>" + mock(options)));
  const png = path.join(out, name + ".png");
  execFileSync(chrome, ["--headless=new", "--hide-scrollbars", "--window-size=" + (process.env.SIZE || "2560,1440"), "--virtual-time-budget=4200", "--run-all-compositor-stages-before-draw", "--screenshot=" + png, "file://" + html], {stdio: "ignore"});
  console.log(png, fs.statSync(png).size);
}
if (process.env.TILE) {
  const tile = path.join(root, "wallpaper", "preview.jpg");
  execFileSync("sips", ["-s", "format", "jpeg", "-s", "formatOptions", "80", "-Z", "512", path.join(out, "tile.png"), "--out", tile], {stdio: "ignore"});
  console.log(tile, fs.statSync(tile).size);
}
