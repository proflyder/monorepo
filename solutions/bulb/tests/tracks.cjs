const {chromium}=require('playwright-core'), path=require('node:path'),assert=require('node:assert/strict')
;(async()=>{
 const b=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
 try{
 const p=await b.newPage({offline:true,viewport:{width:1200,height:900}})
 await p.goto(require('url').pathToFileURL(path.resolve('dist/Bulb-Player.html')).href)
 await p.waitForFunction(()=>ready)
 const shots=[],colors=[]
 for(const file of [null,...process.argv.slice(2)]){
   if(file){
     await p.setInputFiles('#file',file)
     await p.waitForFunction(()=>ready&&mode==='local'&&playing)
   }
   const r=await p.evaluate(()=>{
     stop()
     const samples=[],angles=[]
     bulb.resize(800,800)
     for(const t of [2.61,5.63,8.75]){
       bulb.render(t)
       angles.push(bulb.u[15])
       samples.push(bulb.canvas.toDataURL())
     }
     const frames=bulb.frames,levels=bulb.levels
     const pose=bulb.u.slice()
     for(let i=0;i<875;i++)bulb.pushFeatures(frames.subarray(i*10,i*10+10),levels[i])
     bulb.renderLive()
     const live=bulb.u.every((x,i)=>x===pose[i])
     bulb.setTrack(frames,levels)
     bulb.settings.chroma=0
     bulb.render(8.75)
     const fixed=Math.abs(bulb.u[48]-bulb.settings.palette[0])<.00001
     bulb.settings.chroma=1
     return {samples,angles,live,fixed}
   })
   console.log(r.angles)
   assert(r.live&&r.fixed)
   colors.push(r.angles[2]);shots.push(...r.samples)
 }
 if(colors.length>1)assert(Math.max(...colors)-Math.min(...colors)>.2)
 if(shots.length===12){
  await p.evaluate(async shots=>{
   const c=document.createElement('canvas')
   c.width=1200;c.height=900
   const g=c.getContext('2d')
   g.fillStyle='#050511';g.fillRect(0,0,1200,900)
   for(const [i,src] of shots.entries()){
     const im=new Image();im.src=src;await im.decode()
     g.drawImage(im,Math.floor(i/3)*300,i%3*300,300,300)
   }
   document.body.replaceChildren(c)
  },shots)
  await p.screenshot({path:'dist/Tracks.png'})
 }
 }finally{await b.close()}
})()
