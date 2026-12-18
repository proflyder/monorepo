const {chromium}=require('playwright-core')
const {pathToFileURL}=require('node:url')
const {resolve}=require('node:path')
const assert=require('node:assert/strict')

async function check(){
  const browser=await chromium.launch({channel:'chrome',args:['--enable-unsafe-swiftshader']})
  try{
    const page=await browser.newPage({offline:true})
    await page.goto(pathToFileURL(resolve('dist/Bulb-Player.html')).href)
    await page.waitForFunction(()=>ready && bulb.frames?.length>0)
    for(const [intensity,glow] of [[1,1],[1.5,2]]){
      const report=await page.evaluate(({intensity,glow})=>{
        const gl=bulb.gl,n=192
        bulb.setTrack(bulb.frames)
        Object.assign(bulb.settings,{intensity,glow})
        bulb.resize(n,n,1)
        let a=new Uint8Array(n*n*4),b=a.slice(),border=0,peak=0,at=0,still=[]
        const halo=[],motion=[],areas=[]
        for(let i=0;i<n*n;i++){
          const x=i%n,y=Math.floor(i/n)
          if(Math.hypot(x+.5-n/2,y+.5-n/2)>n*.38)halo.push(i*4)
          if(!x||!y||x===n-1||y===n-1)areas.push(i*4)
        }
        const frames=Math.floor(duration*60)
        for(let f=0;f<frames;f++){
          bulb.render(f/60)
          gl.readPixels(0,0,n,n,gl.RGBA,gl.UNSIGNED_BYTE,a)
          if(gl.getError()||gl.isContextLost())throw Error('WebGL readback failed')
          for(const i of areas)border=Math.max(border,a[i+3])
          if(f){
            let sum=0,out=0
            for(let j=0;j<a.length;j++)sum+=Math.abs(a[j]-b[j])
            for(const i of halo)for(let j=i;j<i+3;j++)out+=Math.abs(a[j]-b[j])
            if(!sum)still.push(f)
            motion.push(sum/(a.length*255))
            out/=halo.length*3*255
            if(out>peak){peak=out;at=f/60}
          }
          const tmp=a;a=b;b=tmp
        }
        motion.sort((x,y)=>x-y)
        return {frames,border,still,maxOuterRGB:peak,at,p95:motion[Math.floor(.95*motion.length)],maxRGBA:motion.at(-1)}
      },{intensity,glow})
      console.log({intensity,glow,...report})
      assert(report.frames===2400 && !report.border && report.still.every(f=>f<=3))
      assert(report.maxRGBA<.05 && report.maxOuterRGB>0 && report.maxOuterRGB<.03)
    }
  }finally{await browser.close()}
}
check().catch(e=>{console.error(e);process.exitCode=1})


