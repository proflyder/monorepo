const {chromium}=require('playwright-core'),assert=require('node:assert/strict')
;(async()=>{
 const b=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
 try{
   const p=await b.newPage({offline:true})
   await p.goto(require('node:url').pathToFileURL(require('node:path').resolve(process.argv[2]||'dist/Bulb-Player.html')).href)
   await p.waitForFunction(()=>ready)
   const results=await p.evaluate(()=>{
     const gl=bulb.gl,n=640
     bulb.resize(n,n)
     function rgba(t,rays,glow){
       Object.assign(bulb.settings,{rays,glow,optics:rays})
       bulb.render(t)
       const pixels=new Uint8Array(n*n*4)
       gl.readPixels(0,0,n,n,gl.RGBA,gl.UNSIGNED_BYTE,pixels)
       return pixels
     }
     return [2.6,4.9,8.75,11.9,16.5,24.9].map(t=>{
       const skin=rgba(t,0,0),haze=rgba(t,0,1),all=rgba(t,1,1)
       const lengths=[],profile=[]
       for(let degree=0;degree<360;degree++){
         const theta=degree*Math.PI/180
         let base=0,tip=0
         for(let r=0;r<n/2;r++){
           const j=4*(Math.floor(n/2+r*Math.cos(theta))+n*Math.floor(n/2+r*Math.sin(theta)))+3
           if(skin[j]>60)base=r
           if(all[j]-haze[j]>=5)tip=r
         }
         const radius=base+22
         const j=4*(Math.floor(n/2+radius*Math.cos(theta))+n*Math.floor(n/2+radius*Math.sin(theta)))+3
         profile.push(all[j]-haze[j])
         if(tip>base+2)lengths.push(tip-base)
       }
       lengths.sort((x,y)=>x-y)
       const sharp=Math.max(...profile.map((v,i)=>v-.5*(profile[(i+358)%360]+profile[(i+2)%360])))
       return {t,sharp,count:lengths.length,p10:lengths[Math.floor(lengths.length*.1)],p90:lengths[Math.floor(lengths.length*.9)],max:lengths.at(-1)}
     })
   })
   console.table(results)
   assert(results.every(x=>x.count>20&&x.p90>x.p10+8&&x.sharp<=8))
 }finally{await b.close()}
})()

