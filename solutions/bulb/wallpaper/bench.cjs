const fs = require("node:fs");
const path = require("node:path");
const {execFileSync} = require("node:child_process");

const root = path.resolve(__dirname, "..");
const out = path.join(root, "dist", "wallpaper", "bench.html");
const chrome = process.env.CHROME || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const page = fs.readFileSync(path.join(root, "dist", "wallpaper", "index.html"), "utf8");
const bundle = page.slice(page.indexOf("<script>") + 8, page.lastIndexOf("</script>"));
const engine = bundle.slice(0, bundle.indexOf("(() => {\n  const orb"));
const sizes = [[2560, 1440], [3840, 2160]];
const html = `<!doctype html><html><body><pre id="out"></pre><script>${engine}
const frames=${Number(process.env.FRAMES || 240)};
const module=new WebAssembly.Module(Uint8Array.from(atob(ASSETS.wasm),c=>c.charCodeAt(0)));
const lines=[];
const probe=new Uint8Array(4);
const time=(gl,draw)=>{draw();gl.readPixels(0,0,1,1,gl.RGBA,gl.UNSIGNED_BYTE,probe);const start=performance.now();for(let i=0;i<frames;i++){draw(i);gl.readPixels(0,0,1,1,gl.RGBA,gl.UNSIGNED_BYTE,probe)}return (performance.now()-start)/frames};
for(const [w,h] of ${JSON.stringify(sizes)}){
  const orb=document.createElement('canvas');orb.width=Math.round(h*.66);orb.height=orb.width;
  const light=document.createElement('canvas');
  const bulb=new Bulb(orb,module,ASSETS.vert,ASSETS.frag);
  const spill=new Spill(light,ASSETS.spillVert,ASSETS.spillFrag);
  spill.resize(w,h);
  const feed=new Float32Array(10).fill(.5);
  for(let i=0;i<60;i++)bulb.pushFeatures(feed);
  const info=bulb.gl.getExtension('WEBGL_debug_renderer_info');
  const gpu=info?bulb.gl.getParameter(info.UNMASKED_RENDERER_WEBGL):'unknown';
  const place=[0,.26,.44,w/h];
  const orbMs=time(bulb.gl,i=>bulb.renderLive(((i||0)%10)/10));
  const spillFull=time(spill.gl,()=>spill.draw(bulb,place));
  spill.resize(w/2,h/2);
  const spillHalf=time(spill.gl,()=>spill.draw(bulb,place));
  lines.push(gpu+' | '+w+'x'+h+' | bulb '+orb.width+'px '+orbMs.toFixed(3)+' ms | spill full '+spillFull.toFixed(3)+' ms | spill half-res (wallpaper) '+spillHalf.toFixed(3)+' ms');
  bulb.destroy();spill.destroy();
}
document.getElementById('out').textContent=lines.join('\\n');
</script></body></html>`;
fs.writeFileSync(out, html);
const dom = execFileSync(chrome, ["--headless=new", "--enable-gpu", "--use-angle=metal", "--dump-dom", "file://" + out], {encoding: "utf8"});
console.log(dom.slice(dom.indexOf("<pre id=\"out\">") + 14, dom.indexOf("</pre>")));
