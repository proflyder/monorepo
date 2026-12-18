const {chromium}=require('playwright-core'),path=require('node:path'),assert=require('node:assert/strict')
;(async()=>{
 const b=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
 try{
 const p=await b.newPage({offline:true})
 await p.goto(require('url').pathToFileURL(path.resolve('dist/Bulb-Player.html')).href)
 await p.waitForFunction(()=>ready)
 const res=await p.evaluate((vs)=>{
   bulb.register('reference',vs,assets.frag,true)
   const gl=bulb.gl,n=512
   bulb.resize(n,n)
   const a=new Uint8Array(n*n*4),b=a.slice()
   let error=0,max=0,outside=0
   function read(id,t,buf){
     bulb.use(id);bulb.render(t);gl.readPixels(0,0,n,n,gl.RGBA,gl.UNSIGNED_BYTE,buf)
   }
   for(let i=0;i<48;i++){
    if(i===24){bulb.settings.intensity=1.5;bulb.settings.glow=2}
    const t=0.37+i*.81
    read('reference',t,a);read('tide',t,b)
    for(let j=0;j<a.length;j++){
     const d=Math.abs(a[j]-b[j])
     max=Math.max(max,d);error+=d
     if(d&&Math.hypot((j>>2)%n+.5-n/2,Math.floor(j/4/n)+.5-n/2)>=n/2)outside++
    }
   }
   return {outside,max,mean:error/a.length/48,err:gl.getError()}
 },require('fs').readFileSync('dist/reference.vert','utf8'))
 console.log(res);assert(res.max<4&&res.outside===0&&res.err===0)
 }finally{await b.close()}
})()

