const {chromium}=require('playwright-core')
const assert=require('node:assert/strict')
const path=require('node:path')
;(async()=>{
const browser=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
try{
 const page=await browser.newPage({offline:true,viewport:{width:1100,height:720}})
 const errors=[]
 page.on('pageerror',e=>errors.push(e.message))
 page.on('console',m=>{if(m.type()==='error')errors.push(m.text())})
 page.setDefaultTimeout(9000)
 await page.goto(require('node:url').pathToFileURL(path.resolve('dist/Bulb-Player.html')).href)
 await page.waitForFunction(()=>ready)
 assert.equal(await page.evaluate(()=>bulb.frames.length),40000)
 await page.click('#play')
 await page.waitForFunction(()=>bulb.cursor>20)
 await page.click('#play')
 await page.click('#tune')
 await page.locator('#scale').fill('75')
 assert.equal(await page.evaluate(()=>bulb.settings.scale),.75)
 await page.locator('#scale').fill('100')
 await page.selectOption('#material','ribbon')
 await page.waitForTimeout(120)
 assert.equal(await page.evaluate(()=>bulb.gl.getError()),0)
 await page.screenshot({path:'dist/ribbon.png'})
 await page.selectOption('#material','tide')
 await page.selectOption('#source','study')
 await page.evaluate(()=>stop())
 const check=await page.evaluate(()=>{
  const gl=bulb.gl
  bulb.resize(256,256)
  function sample(t){
   bulb.render(t)
   const data=new Uint8Array(256*256*4)
   gl.readPixels(0,0,256,256,gl.RGBA,gl.UNSIGNED_BYTE,data)
   return data
  }
  const diff=(a,b)=>a.reduce((s,v,i)=>s+Math.abs(v-b[i]),0)/a.length
  const first=sample(1.06)
  const crossing=sample(2.78)
  const alpha=sample(9.5).filter((_,i)=>i%4===3)
  const results={same:diff(first,sample(1.06)),change:diff(first,crossing),alpha:Math.max(...alpha),error:gl.getError()}
  results.boundaries=[1,2.5,2.68,6,7,7.15,7.3,7.45,7.6,7.75,7.9,8.05].map(t=>diff(sample(t-.00001),sample(t+.00001)))
  resize()
  return results
 })
 console.log('Offscreen study',check)
 assert.equal(check.same,0);assert(check.change>1);assert(check.alpha>20&&check.alpha<=90)
 assert.equal(check.error,0);assert(Math.max(...check.boundaries)<.1)
 await page.click('#close')
 await page.setViewportSize({width:390,height:844})
 for(const name of process.argv.slice(2)){
  await page.setInputFiles('#file',path.resolve(name))
  await page.waitForFunction(()=>ready&&mode==='local'&&playing)
  await page.waitForFunction(()=>bulb.cursor>10)
  const result=await page.evaluate(()=>{
   stop();pos=duration*.68;draw()
   const first=bulb.u.slice()
   pos=duration*.2;draw();pos=duration*.68;draw()
   return {duration,impacts:bulb.frames.filter((x,i)=>i%10===7&&x>0).length,seek:first.every((v,i)=>v===bulb.u[i]),error:bulb.gl.getError()}
  })
  console.log(result);assert.equal(result.error,0);assert(result.seek)
 }
 assert.deepEqual(errors,[])
 console.log('Offline player OK')
}finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1})
