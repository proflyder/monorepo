const {chromium}=require('playwright-core'),assert=require('node:assert/strict')
;(async()=>{
 const b=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
 try{
 const page=await b.newPage({offline:true,viewport:{width:390,height:844}})
 const errors=[]
 page.on('pageerror',e=>errors.push(e.message))
 await page.goto(require('node:url').pathToFileURL(require('node:path').resolve(process.argv[2]||'dist/Bulb-Player.html')).href)
 await page.waitForFunction(()=>ready)
 await page.fill('#volume','42')
 await page.click('#mute')
 await page.click('#play')
 await page.waitForFunction(()=>bulb.cursor>40)
 await page.screenshot({path:'dist/volume-test.png'})
 assert(await page.evaluate(()=>volume.gain.value===0&&bulb.activity<.011))
 await page.click('#mute')
 await page.waitForFunction(()=>bulb.activity>.16&&Math.abs(volume.gain.value-.42)<.001)
 await page.click('#mute')
 await page.waitForFunction(()=>bulb.activity<.015)
 const a=await page.evaluate(()=>bulb.u[1])
 await page.waitForFunction(x=>bulb.u[1]>x+.01,a)
 await page.click('#play')
 const paused=await page.evaluate(()=>bulb.u[1])
 await page.waitForTimeout(150)
 assert.equal(await page.evaluate(()=>bulb.u[1]),paused)
 const data=await page.evaluate(()=>{
  const {frames,levels,gl}=bulb
  bulb.resize(160,160)
  return [0,.1,.2,.25,.3,.5,.75,1].map(g=>{
    bulb.setTrack(frames,levels);bulb.setSourceGain(g)
    let sum=0,change=0
    let a=new Uint8Array(160*160*4),b=a.slice()
    for(let i=0;i<=240;i++){
      bulb.render(2+i/60)
      gl.readPixels(0,0,160,160,gl.RGBA,gl.UNSIGNED_BYTE,a)
      if(i){
        for(let k=0;k<a.length;k++)change+=Math.abs(a[k]-b[k])
        sum+=bulb.activity
      }
      ;[a,b]=[b,a]
    }
    return {gain:g,activity:sum*100/240,change:change/240/a.length}
  })
 })
 console.table(data)
 assert(data[0].change>0&&data[0].change<data.at(-1).change*.3)
 assert(data.every((x,i)=>x.activity>=.99999&&x.activity<=100&&(!i||x.activity>data[i-1].activity)))
 assert(data[3].activity>data.at(-1).activity*.6 && data[3].change>data.at(-1).change*.45)
 assert(data[2].activity-1>data.at(-1).activity-data[2].activity)
 assert.deepEqual(errors,[])
 }finally{await b.close()}
})()

