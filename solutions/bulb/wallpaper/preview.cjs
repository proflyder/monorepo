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

function mock(options) {
  return `<script>
(() => {
  const frames = ${JSON.stringify(fixture)};
  const listeners = {};
  for (const name of ["Audio", "MediaProperties", "MediaPlayback", "MediaTimeline", "MediaThumbnail"]) {
    window["wallpaperRegister" + name + "Listener"] = callback => { listeners[name] = callback; };
  }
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

const shots = [
  ["live-fallback", {properties: {reflections: {value: true}}}],
  ["live-cover", {properties: {reflections: {value: true}}, artwork}],
  ["live-no-reflections", {properties: {reflections: {value: false}}, artwork}],
  ["live-black-diagnostics", {properties: {blackbackground: {value: true}, diagnostics: {value: true}, reflections: {value: true}}, artwork}]
].filter(([, options]) => options.artwork !== undefined || !("artwork" in options));

fs.mkdirSync(out, {recursive: true});
for (const [name, options] of shots) {
  const html = path.join(out, name + ".html");
  fs.writeFileSync(html, page.replace("<head>", "<head>" + mock(options)));
  const png = path.join(out, name + ".png");
  execFileSync(chrome, ["--headless=new", "--hide-scrollbars", "--window-size=1600,900", "--virtual-time-budget=4200", "--run-all-compositor-stages-before-draw", "--screenshot=" + png, "file://" + html], {stdio: "ignore"});
  console.log(png, fs.statSync(png).size);
}
