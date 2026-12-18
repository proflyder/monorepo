const {chromium}=require('playwright-core'),assert=require('node:assert/strict')
;(async()=>{
 const b=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
 try{
  const p=await b.newPage({offline:true,viewport:{width:260,height:260}})
  await p.goto(require('url').pathToFileURL(require('path').resolve('dist/Bulb-View.html')).href)
  const result=await p.evaluate(async()=>{
    const cfg=view.preset(),t0=performance.now()
    const values=new Float32Array([.6,.4,.3,.7,.5,.3,.1,0,0,0])
    let count=0,maxLate=0
    while(count<6000){
      const due=t0+10*count
      if(performance.now()<due)await new Promise(r=>setTimeout(r,due-performance.now()))
      maxLate=Math.max(maxLate,performance.now()-due)
      cfg.glow=(count%201)/100
      cfg.rays=2-cfg.glow
      cfg.scale=[1,.75,1.5][Math.floor(count/100)%3]
      cfg.material=count%200<100?'ribbon':'tide'
      values[7]=count%50===0?.7:0
      BulbView.configure(cfg)
      BulbView.features(values)
      count++
    }
    view.renderLive()
    return {elapsed:performance.now()-t0,count,maxLate,err:view.gl.getError(),lost:view.gl.isContextLost()}
  })
  console.log(result)
  assert(!result.err&&!result.lost&&result.count===6000)
 }finally{await b.close()}
})()
