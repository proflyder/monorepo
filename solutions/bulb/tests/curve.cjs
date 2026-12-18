const {chromium}=require('playwright-core'),assert=require('node:assert/strict')
;(async()=>{
 const b=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
 try {
  const p=await b.newPage({offline:true,viewport:{width:390,height:844},deviceScaleFactor:2})
  await p.goto(require('node:url').pathToFileURL(require('node:path').resolve(process.argv[2]||'dist/Bulb-Player.html')).href)
  await p.waitForFunction(()=>ready)
  if(process.argv[2])assert.equal(await p.inputValue('#volume'),'25')
  await p.click('#tune')
  await p.evaluate(()=>{pos=3;draw()})
  await p.locator('#curveBox').screenshot({path:'dist/Response.png'})
  for(const k of [1,5,9,20]){
   await p.fill('#slope',String(k))
   const result=await p.evaluate(()=>{
     const path=document.getElementById('responsePath')
     const pathY=Number(path.getAttribute('d').split('L')[54].split(' ')[1])
     return {y:pathY,slope:bulb.preset().slope}
   })
   assert.equal(result.slope,k)
   assert(Math.abs(result.y-(120-108*k/(3+k)))<.01)
  }
  await p.click('#defaults')
  assert.equal(await p.inputValue('#slope'),'9')
 }finally{await b.close()}
})()
