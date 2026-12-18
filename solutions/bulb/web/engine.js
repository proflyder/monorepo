class BulbAnalyzer {
  constructor(wasm,rate=48000){
    this.w=new WebAssembly.Instance(wasm).exports
    this.reset(rate)
  }
  reset(rate=this.rate){
    if(rate!==44100&&rate!==48000)throw RangeError('Expected 44100 or 48000 Hz')
    const w=this.w,ptr=w.init_audio(rate)
    this.rate=rate;this.tick=0
    this.pcm=new Float32Array(w.memory.buffer,ptr,9600)
    this.levels=new Float32Array(w.memory.buffer,w.levels(),11)
    this.slots=Array.from({length:11},(_,i)=>new Float32Array(w.memory.buffer,w.features()+40*i,10))
  }
  process(left,right,onFrame){
    right=right??left
    if(!(left instanceof Float32Array)||!(right instanceof Float32Array)||left.length!==right.length||typeof onFrame!=='function')throw TypeError('Invalid PCM or callback')
    for(let i=0;i<left.length;i+=4800){
      const n=Math.min(4800,left.length-i)
      this.pcm.set(left.subarray(i,i+n))
      this.pcm.set(right.subarray(i,i+n),4800)
      const count=this.w.analyze(n)
      for(let j=0;j<count;j++)onFrame(this.slots[j],++this.tick,this.levels[j])
    }
  }
}

class Bulb {
  constructor(canvas, wasm, vs, fs) {
    this.wasm = new WebAssembly.Instance(wasm).exports
    this.canvas = canvas
    this.cursor = 0
    this.sourceGain=1
    this.frames = null
    this.settings = { slope:9, intensity:1, smooth:.5, opacity:1, glow:1, rays:1, optics:1, chroma:1, clarity:.45, scale:1,
      palette:[.19,.96,.84, 1,.27,.16, .36,.19,1] }
    const gl=this.gl=canvas.getContext('webgl2',{alpha:true,premultipliedAlpha:true,antialias:false,depth:false})
    if(!gl) throw Error('Нужен браузер с включённым WebGL 2')
    this.materials=new Map()
    this.register('tide',vs,fs,true,72)
    this.use('tide')
    this.ubo=gl.createBuffer()
    gl.bindBuffer(gl.UNIFORM_BUFFER,this.ubo)
    gl.bufferData(gl.UNIFORM_BUFFER,256,gl.DYNAMIC_DRAW)
    gl.bindBufferBase(gl.UNIFORM_BUFFER,0,this.ubo)
    this.max=gl.getParameter(gl.MAX_VIEWPORT_DIMS)
    this.ticks=new Float32Array(this.wasm.memory.buffer,this.wasm.features(),10)
    this.resize(canvas.width||1,canvas.height||1)
  }
  register(id,vs,fs,square=false,vertices=3){
    if(this.materials.has(id))throw Error('Повторный идентификатор материала')
    const gl=this.gl,program=gl.createProgram()
    for(const [type,text] of [[gl.VERTEX_SHADER,vs],[gl.FRAGMENT_SHADER,fs]]){
      const shader=gl.createShader(type)
      gl.shaderSource(shader,text);gl.compileShader(shader)
      if(!gl.getShaderParameter(shader,gl.COMPILE_STATUS))throw Error(gl.getShaderInfoLog(shader))
      gl.attachShader(program,shader);gl.deleteShader(shader)
    }
    gl.linkProgram(program)
    if(!gl.getProgramParameter(program,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(program))
    for(let i=0;i<gl.getProgramParameter(program,gl.ACTIVE_UNIFORM_BLOCKS);i++)gl.uniformBlockBinding(program,i,0)
    this.materials.set(id,{program,square,vertices})
  }
  use(id){
    const material=this.materials.get(id)
    if(!material)throw Error('Неизвестный материал')
    this.materialId=id;this.material=material
    this.gl.useProgram(material.program)
  }
  preset(){
    return {version:1,material:this.materialId,...this.settings,palette:[...this.settings.palette]}
  }
  applyPreset(p,width,height){
    const limits={slope:[1,20],intensity:[0,1.5],smooth:[0,1],chroma:[0,1],opacity:[0,1],glow:[0,2],rays:[0,2],optics:[0,2],clarity:[0,1],scale:[.25,2]}
    const valid=x=>Number.isFinite(x)&&x>=0&&x<=1
    if(!p||p.version!==1||!this.materials.has(p.material)||!Array.isArray(p.palette)||
       p.palette.length!==9||!Array.from(p.palette).every(valid)||
       Object.keys(p).some(k=>!Object.hasOwn(limits,k)&&!['version','material','palette'].includes(k)))
      throw Error('Invalid Bulb preset')
    if(!Object.hasOwn(p,"optics"))p={...p,optics:1}
    if(!Object.hasOwn(p,"slope"))p={...p,slope:9}
    const next={palette:p.palette.slice()}
    for(const [key,[min,max]] of Object.entries(limits)){
      if(!Number.isFinite(p[key])||p[key]<min||p[key]>max)throw RangeError(key)
      next[key]=p[key]
    }
    this.resize(width,height,next.scale)
    this.use(p.material)
    Object.assign(this.settings,next)
  }
  setSourceGain(gain){
    if(!Number.isFinite(gain)||gain<0||gain>1)throw RangeError('Expected source gain 0..1')
    this.sourceGain=gain
  }
  pushFeatures(values,level=values?.[3]){
    if(values?.length!==10)throw RangeError('Expected ten features')
    if(!this.live){this.setTrack(null);this.live=true}
    this.ticks.set(values)
    this.wasm.push(this.settings.smooth,level*this.sourceGain,this.settings.slope)
    this.cursor++
  }
  renderLive(fraction=1){
    if(!this.live||!Number.isFinite(fraction))throw Error('Missing live data or invalid phase')
    this.render((this.cursor-1+Math.max(0,Math.min(1,fraction)))*.01)
  }
  setTrack(frames,levels=null){
    if(levels!==null&&(!(levels instanceof Float32Array)||levels.length*10!==frames?.length))throw RangeError("Invalid levels")
    this.levels=levels
    if(frames!==null&&(!(frames instanceof Float32Array)||frames.length%10))throw Error('Некорректный массив признаков')
    this.live=false;this.frames=frames
    this.cursor=0;this.wasm.reset()
    this.staticPose=null
  }
  resize(width,height,scale=this.settings.scale){
    if(!Number.isFinite(scale)||scale<.25||scale>2||![width,height].every(x=>Number.isSafeInteger(x)&&x>0))throw Error('Некорректный размер')
    let w=Math.max(1,Math.round(width*scale)),h=Math.max(1,Math.round(height*scale))
    if(w>this.max[0]||h>this.max[1]||w*h>33554432)throw Error('Запрошенный размер превышает лимит этого веб-плеера')
    const c=this.canvas
    if(w!==c.width||h!==c.height){
      const old=[c.width,c.height]
      c.width=w;c.height=h
      if(this.gl.drawingBufferWidth!==w||this.gl.drawingBufferHeight!==h){
        c.width=old[0];c.height=old[1]
        throw Error('Браузер отказал в выделении буфера')
      }
    }
    this.settings.scale=scale
    this.gl.viewport(0,0,w,h)
    this.bounds=[Math.floor((w-Math.min(w,h))/2),Math.floor((h-Math.min(w,h))/2),Math.min(w,h)+1,Math.min(w,h)+1]
  }
  render(t){
    if(!Number.isFinite(t))return
    const engine=this.wasm,cfg=this.settings,frames=this.frames
    t=Math.max(0,t)
    if(frames){
      const frame=Math.min(Math.ceil(t*100),frames.length/10)
      if(frame<this.cursor){engine.reset();this.cursor=0}
      while(this.cursor<frame){
        for(let i=0;i<10;i++)this.ticks[i]=frames[this.cursor*10+i]
        engine.push(cfg.smooth,(this.levels?.[this.cursor]??this.ticks[3])*this.sourceGain,cfg.slope);this.cursor++
      }
    }
    const gl=this.gl,c=this.canvas,ptr=engine.sample(t,c.width/c.height,!frames&&!this.live)
    if(this.u?.buffer!==engine.memory.buffer||this.u.byteOffset!==ptr){
      this.u=new Float32Array(engine.memory.buffer,ptr,64)
      this.ticks=new Float32Array(engine.memory.buffer,engine.features(),10)
    }
    let u=this.u
    if(cfg.intensity===0){
      if(!this.staticPose)this.staticPose=u.slice()
      const aspect=u[0]
      u.set(this.staticPose);u[0]=aspect
    }else this.staticPose=null
    this.activity=u[2]
    u[2]*=cfg.intensity;u[3]*=cfg.opacity
    for(let i=0;i<9;i++)u[48+i+Math.floor(i/3)]=cfg.palette[i]
    u[60]=.5+.5*cfg.rays;u[61]=cfg.glow;u[62]=cfg.clarity
    engine.tint_palette(cfg.chroma)
    if(this.materialId==='tide'&&cfg.optics!==1)u[9]=-1-cfg.optics
    gl.bufferSubData(gl.UNIFORM_BUFFER,0,u)
    gl.clear(gl.COLOR_BUFFER_BIT)
    if(this.material.square){gl.enable(gl.SCISSOR_TEST);gl.scissor(...this.bounds)}
    gl.drawArrays(gl.TRIANGLES,0,this.material.vertices)
    gl.disable(gl.SCISSOR_TEST)
  }
  destroy(){
    this.gl.deleteBuffer(this.ubo)
    for(const {program} of this.materials.values())this.gl.deleteProgram(program)
    this.materials.clear();this.frames=null;this.levels=null
  }
}

