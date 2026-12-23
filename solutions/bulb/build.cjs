const fs=require('node:fs'), {execFileSync}=require('node:child_process')
const read=p=>fs.readFileSync(p,'utf8'), b64=p=>fs.readFileSync(p).toString('base64')
const run=(program,args)=>execFileSync(program,args,{stdio:'inherit'})
fs.mkdirSync('dist',{recursive:true})
run('cargo',['build','--locked','--target','wasm32-unknown-unknown','--release'])
for(const name of ['tide','ribbon','spill'])for(const [file,entry] of [['frag','fs_main'],['vert','vs_main']]){
 run('naga',['--profile','es300','--entry-point',name==='tide'&&file==='vert'?'vs_disc':entry,'--keep-coordinate-space','shaders/'+name+'.wgsl','dist/'+name+'.'+file])
}
const assets={
 wasm:b64('target/wasm32-unknown-unknown/release/bulb.wasm'),
 vert:read('dist/tide.vert'),frag:read('dist/tide.frag'),worker:read('web/worker.js'),
 ribbon:[read('dist/ribbon.vert'),read('dist/ribbon.frag')],
 license:read('presentation/font-license.txt')
}
const js=['const assets='+JSON.stringify(assets),read('web/engine.js'),read('web/player.js')].join(';\n')
const page=read('web/player.html').replace(/url\((latin|cyrillic).woff2\)/g,(_,lang)=>'url(data:font/woff2;base64,'+b64('presentation/'+lang+'.woff2')+')').replace('/*BUNDLE*/',()=>js.replace(/<\/script/gi,'<\\/script'))
fs.writeFileSync('dist/Bulb-Player.html',page)
fs.writeFileSync('dist/bulb.mjs','const assets='+JSON.stringify(assets)+';\n'+read('web/engine.js')+
 '\nexport {Bulb,BulbAnalyzer,assets};const compiled=WebAssembly.compile(Uint8Array.from(atob(assets.wasm),c=>c.charCodeAt(0)));export async function createAnalyzer(rate){return new BulbAnalyzer(await compiled,rate)}export async function createBulb(canvas){const b=new Bulb(canvas,await compiled,assets.vert,assets.frag);b.register("ribbon",...assets.ribbon,false);return b}')
console.log('dist/Bulb-Player.html',Buffer.byteLength(page),'bytes')
const widget=read('web/widget.html').replace('/*BUNDLE*/',()=>('const assets='+JSON.stringify({wasm:assets.wasm,vert:assets.vert,frag:assets.frag,ribbon:assets.ribbon})+';\n'+read('web/engine.js')).replace(/<\/script/gi,'<\\/script'))
fs.writeFileSync('dist/Bulb-View.html',widget)
run('naga',['--profile','es300','--entry-point','vs_main','--keep-coordinate-space','shaders/tide.wgsl','dist/reference.vert'])
