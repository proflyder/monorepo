const assert=require('node:assert/strict'),{chromium}=require('playwright-core')
const file=name=>require('node:url').pathToFileURL(require('node:path').resolve('dist/Bulb-'+name+'.html')).href
;(async()=>{
 const b=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
 try{
   const p=await b.newPage({offline:true,viewport:{width:390,height:844}})
   const errors=[]
   p.on('pageerror',e=>errors.push(e.message))
   await p.goto(file('Player'))
   await p.waitForFunction(()=>ready)
   await p.click('#tune')
   await p.fill('#slope','13')
   await p.fill('#optics','175')
   assert.equal(await p.evaluate(()=>bulb.settings.optics),1.75)
   await p.fill('#chroma','27')
   await p.fill('#scale','75')
   await p.selectOption('#material','ribbon')
   const original=await p.evaluate(()=>bulb.preset())
   const [download]=await Promise.all([p.waitForEvent('download'),p.click('#save')])
   await p.click('#defaults')
   await p.selectOption('#material','tide')
   await p.setInputFiles('#presetFile',await download.path())
   await p.waitForFunction(()=>bulb.settings.chroma===.27)
   assert.deepEqual(await p.evaluate(()=>bulb.preset()),original)
   await p.goto(file('View'))
   assert.deepEqual(errors,[])
   const report=await p.evaluate(preset=>{
     const legacy={...preset}
     delete legacy.optics;delete legacy.slope
     BulbView.configure(legacy)
     if(BulbView.preset().slope!==9||BulbView.preset().optics!==1)throw Error('Legacy preset')
     BulbView.configure(preset)
     const before=JSON.stringify(BulbView.preset())
     for(const bad of [{slope:0},{slope:21},{scale:0},{version:42},{glow:NaN},{palette:[1,2,3]},{material:'invalid'}]){
       let rejected=false
       try{BulbView.configure({...preset,...bad})}catch{rejected=true}
       if(!rejected||JSON.stringify(BulbView.preset())!==before)throw Error('Partial commit')
     }
     const levels=[]
     for(const rate of [44100,48000]){
       BulbView.reset(rate)
       const s=Int16Array.from({length:rate/10},(_,i)=>Math.sin(i*Math.PI*2*80/rate)*8192)
       for(let i=0;i<12;i++)BulbView.pcm16(btoa(String.fromCharCode(...new Uint8Array(s.buffer))),1)
       view.renderLive()
       levels.push(view.u[4])
     }
     const gl=view.gl
     const result={levels,err:gl.getError(),width:view.canvas.width}
     BulbView.dispose()
     return result
   },original)
   console.log(report)
   assert(report.levels.every(v=>v>.7)&&!report.err&&report.width===293)
   assert.deepEqual(errors,[])
 }finally{await b.close()}
})()


