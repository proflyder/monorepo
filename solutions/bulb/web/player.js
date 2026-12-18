'use strict'
const $=s=>document.querySelector(s), panel=$('aside'), play=$('#play'), seek=$('#seek')
const scriptURL=URL.createObjectURL(new Blob([assets.worker],{type:'text/javascript'}))
let m,bulb,ctx,node,volume,buffer=null,worker,duration=40,pos=0,playing=false,muted=false,base=0
let job=0,mode='music',ready=false,seekResume=false,animateId=0,idle,noticeTimer,lastUI=-1
let visualTime=0,lastClock=0
const presets=[
 ['Сумерки',['#31f4d6','#ff4529','#5c30ff']],
 ['Иней',['#bdeaff','#bb54ff','#6335ee']],
 ['Янтарь',['#ffe4a0','#ff7032','#bb2873']],
 ['Глубина',['#73ffde','#3693ff','#3522b0']]
]
function message(text,stay=false){
 clearTimeout(noticeTimer);$('#notice').textContent=text;$('#notice').hidden=!text
 if(!stay)noticeTimer=setTimeout(()=>$('#notice').hidden=true,3600)
}
let gain=1,restoreGain=1
function setGain(value){
 gain=Math.max(0,Math.min(1,value))
 muted=gain===0
 if(!muted)restoreGain=gain
 bulb.setSourceGain(gain)
 if(ctx){
   const now=ctx.currentTime
   volume.gain.cancelScheduledValues(now)
   volume.gain.setValueAtTime(volume.gain.value,now)
   volume.gain.linearRampToValueAtTime(gain,now+.025)
 }
 $('#volume').value=Math.round(100*gain)
 $('#level').value=$('#volume').value+'%'
 if(!panel.hidden)showCurve()
 refresh()
}
function initAudio(){
 if(!ctx){ctx=new AudioContext({sampleRate:48000});volume=ctx.createGain();volume.connect(ctx.destination)}
 ctx.resume().catch(()=>message('Для звука нужно разрешение браузера'))
}
function stamp(t){return Math.floor(t/60)+':'+String(Math.floor(t%60)).padStart(2,'0')}
function position(){
 if(!playing)return pos
 if(mode==='study')return Math.min(duration,performance.now()/1000-base)
 let now=ctx.currentTime
 const out=ctx.getOutputTimestamp?.()
 if(out&&out.performanceTime>0&&out.contextTime>0&&ctx.state==='running'){
   now=Math.min(now,out.contextTime+(performance.now()-out.performanceTime)/1000)
 }
 const raw=Math.min(duration,Math.max(pos,now-base))
 const wall=performance.now()/1000,dt=wall-lastClock
 lastClock=wall
 const predicted=visualTime+dt,error=raw-predicted
 if(ctx.state!=='running'||raw===pos||Math.abs(error)>.08||dt>.12||raw===duration)visualTime=raw
 else visualTime=predicted+Math.max(-dt*.1,Math.min(dt*.1,error*.12))
 return Math.min(duration,visualTime)
}
let peaks=[]
function analyzePeaks(){
 const data=buffer?.getChannelData(0)
 peaks=Array.from({length:240},(_,i)=>{
  if(!data)return .12+.76*Math.abs(Math.sin(i*.15)*Math.cos(i*.21))
  const start=Math.floor(i*data.length/240),end=Math.floor((i+1)*data.length/240)
  let power=0
  for(let j=start;j<end;j+=8)power+=data[j]**2
  return Math.min(1,Math.sqrt(power*8/Math.max(1,end-start))*4)
 })
}
function waveform(t){
 const canvas=$('#graph'),g=canvas.getContext('2d')
 const w=canvas.width,h=canvas.height,n=Math.floor(canvas.clientWidth/4)
 g.clearRect(0,0,w,h)
 const gradient=g.createLinearGradient(0,0,w,0)
 gradient.addColorStop(0,'#ffa698');gradient.addColorStop(.46,'#ad9bff');gradient.addColorStop(1,'#6cf4d2')
 for(let i=0;i<n;i++){
   const a=(.08+.89*(peaks[Math.floor(i/n*peaks.length)]||0))*h
   g.fillStyle=i/n<=t/duration?gradient:'#49485c'
   g.fillRect(i*w/n,(h-a)*.5,w/n*.53,a)
 }
}
function draw(){
 if(!bulb)return
 const t=position()
 bulb.render(ready?t:2.78)
 if(!playing||(!document.body.classList.contains('clean')&&Math.abs(t-lastUI)>.03)){
  if(!seekResume)seek.value=t
  if(!panel.hidden&&mode!=='study')showCurve()
  waveform(t);$('#clock').textContent=stamp(t)+' / '+stamp(duration);lastUI=t
 }
 return t
}
function frame(){
 if(draw()>=duration){stop();pos=duration;draw();return}
 if(playing&&!document.hidden)animateId=requestAnimationFrame(frame)
}
function refresh(){
 const icon=playing?'M5 4H10V20H5ZM14 4H19V20H14Z':'M6 3L21 12L6 21Z'
 $('#play path').setAttribute('d',icon)
 play.setAttribute('aria-label',playing?'Пауза':'Играть')
 play.disabled=seek.disabled=!ready
 $('#curveBox').hidden=mode==='study'
 $('#mute').setAttribute('aria-pressed',String(muted))
 $('#volume').disabled=$('#mute').disabled=mode==='study'
 $('#speaker').setAttribute('d',muted||mode==='study'?'M16 9L22 15M22 9L16 15':'M16 8q4 4 0 8M19 5q7 7 0 14')
}
function stop(){
 pos=position();playing=false
 cancelAnimationFrame(animateId)
 if(node){node.stop();node.disconnect();node=null}
 refresh();wake()
}
function start(){
 if(!ready||playing)return
 if(pos>=duration-.001)pos=0
 if(buffer){
  initAudio()
  node=ctx.createBufferSource();node.buffer=buffer;node.connect(volume)
  volume.gain.cancelScheduledValues(ctx.currentTime)
  volume.gain.setValueAtTime(gain,ctx.currentTime)
  const when=ctx.currentTime+.025
  base=when-pos;node.start(when,pos)
 }else base=performance.now()/1000-pos
 visualTime=pos;lastClock=performance.now()/1000
 playing=true;refresh();frame();wake()
}
function wake(){
 clearTimeout(idle);document.body.classList.remove('clean')
 if(playing&&panel.hidden&&!seekResume)idle=setTimeout(()=>document.body.classList.add('clean'),3800)
}
function dimensions(square){
 const space=$('#space')
 const size=Math.max(1,Math.floor(Math.min(space.clientWidth*1.12,space.clientHeight*1.2,innerHeight*1.02)))
 return square?[size,size]:[space.clientWidth,space.clientHeight]
}
function resize(scale=bulb.settings.scale){
 const c=$('#orb'),[width,height]=dimensions(bulb.material.square)
 c.style.width=width+'px';c.style.height=height+'px'
 try{
 bulb.resize(Math.round(width*devicePixelRatio),Math.round(height*devicePixelRatio),scale)
 $('#pixels').textContent=c.width+' × '+c.height+' px · область эффекта'
 }catch(e){message(e.message);return false}
 const g=$('#graph');g.width=Math.round(g.clientWidth*devicePixelRatio);g.height=Math.round(g.clientHeight*devicePixelRatio)
 draw();return true
}
async function load(type,file,autoplay){
 const id=++job
 stop();worker?.terminate();ready=false;seekResume=false;pos=0;buffer=null;mode=type
 bulb.setTrack(null);refresh();$('#source').value=type
 $('#title').textContent=file?file.name.replace(/\.[^.]+$/,''):'Перелив'
 $('#kind').textContent='Подготовка…';message('')
 if(autoplay&&type!=='study')initAudio()
 function done(frames,track,levels=null){
  if(id!==job)return
  worker?.terminate();worker=null;buffer=track;bulb.setTrack(frames,levels)
  duration=track?.duration||12;ready=true;seek.max=duration;pos=0
  $('#kind').textContent=type==='study'?'Этюд без звука':type==='music'?'Встроенный трек':'Локальный файл'
  $('#smooth').disabled=mode==='study'
  analyzePeaks();refresh();draw();if(autoplay)start()
 }
 function fail(e){
  if(id!==job)return
  worker?.terminate();worker=null;$('#kind').textContent='Выбери источник'
  message(e.message||'Ошибка декодирования. Выбери другой файл.',true)
 }
 if(type==='study'){done(null,null);return}
 try{
 let track
 if(file){
  if(file.size>120*1024*1024)throw Error('Для этой версии выбери файл до 120 МиБ')
  track=await ctx.decodeAudioData(await file.arrayBuffer())
  if(id!==job)return
  if(track.duration>600||track.duration<.1||track.numberOfChannels>2)throw Error('Выбери моно или стерео до 10 минут')
 }
 const workerInstance=worker=new Worker(scriptURL)
 let offset=0,at=0,frames,levels
 function next(){
  if(!frames){levels=new Float32Array(Math.ceil(track.duration*100));frames=new Float32Array(levels.length*10)}
  if(offset>=track.length){done(frames,track,levels);return}
  const end=Math.min(track.length,offset+480000)
  const left=track.getChannelData(0).slice(offset,end)
  const right=track.numberOfChannels>1?track.getChannelData(1).slice(offset,end):null
  workerInstance.postMessage({left,right},right?[left.buffer,right.buffer]:[left.buffer])
  offset=end
 }
 workerInstance.onerror=fail
 workerInstance.onmessage=({data})=>{
  if(id!==job)return
  try{
   if(data.error)throw Error(data.error)
   if(data.song){
    track=new AudioBuffer({numberOfChannels:1,sampleRate:48000,length:data.song.length})
    track.copyToChannel(data.song,0)
   }
   if(data.output){frames.set(data.output,at);levels.set(data.levels,at/10);at+=data.output.length;$('#kind').textContent='Анализ · '+Math.round(100*offset/track.length)+'%'}
   next()
  }catch(e){fail(e)}
 }
 workerInstance.postMessage({module:m,rate:track?.sampleRate||48000,synth:!file})
 }catch(e){fail(e)}
}
function palette(index){
 const inks=[...document.querySelectorAll('.ink')]
 const [name,colors]=index<0?['Своя',inks.map(i=>i.value)]:presets[index]
 inks.forEach((input,i)=>{input.value=colors[i]})
 $('#colorName').textContent=name
 bulb.settings.palette=colors.flatMap(color=>color.slice(1).match(/../g).map(v=>parseInt(v,16)/255))
 Array.from($('#swatches').children).forEach((b,i)=>b.setAttribute('aria-pressed',String(index===i)))
 draw()
}
let lastSlope=0
function showCurve(){
 const k=bulb.settings.slope
 const x=i=>28+216*i
 const y=i=>120-108*(bulb.wasm.response(i,k)-.01)/.99
 if(lastSlope!==k){
   lastSlope=k
   const line=Array.from({length:217},(_,j)=>(j?'L':'M')+(28+j)+' '+y(j/216).toFixed(2)).join('')
   $('#responsePath').setAttribute('d',line)
   $('#fillCurve').setAttribute('d',line+'L244 120Z')
   $('#slope').value=k
   $('#slopeOut').value=k+'×'
 }
 const i=Math.max(0,bulb.cursor-1)
 const level=Math.min(1,(bulb.levels?.[i]??0)*bulb.sourceGain)
 $('#marker').setAttribute('cx',x(level))
 $('#marker').setAttribute('cy',y(level))
 $('#guide').setAttribute('d','M28 '+y(level)+'H'+x(level)+'V120')
 $('#activity').textContent=Math.round(100*bulb.activity)+' / 100'
}
function configure(){
 $('#slope').oninput=e=>{bulb.settings.slope=Number(e.target.value);showCurve()}
 document.querySelectorAll('.ink').forEach(i=>i.oninput=()=>{const c=$('#chroma');c.value=0;c.oninput();palette(-1)})
 $('#material').onchange=e=>{
  const last=bulb.material.square?'tide':'ribbon'
  bulb.use(e.target.value)
  if(!resize()){bulb.use(last);e.target.value=last;resize()}
  $('#optics').parentNode.hidden=$('#rays').parentNode.hidden=e.target.value==='ribbon'
  $('.logo span').textContent=$('aside h2').textContent=e.target.selectedOptions[0].text
 }
 for(const [i,[name,c]] of presets.entries()){
  let b=document.createElement('button');b.title=name;b.setAttribute('aria-label',name)
  b.style.background='linear-gradient(45deg,'+c[1]+','+c[2]+','+c[0]+')'
  b.onclick=()=>palette(i);$('#swatches').append(b)
 }
 const defaults={...bulb.settings}
 for(const [key,title,max] of [['chroma','Цвет от музыки',100],['intensity','Интенсивность',150],['smooth','Инерция',100],['opacity','Непрозрачность',100],['glow','Свечение',200],['optics','Блики',200],['rays','Перелив света',200],['clarity','Прозрачность слоёв',100],['scale','Масштаб рендера',200]]){
   const label=document.createElement('label')
   label.innerHTML='<span class="row">'+title+'<output></output></span><input type="range" id="'+key+'">'
   const input=label.querySelector('input'),out=label.querySelector('output')
   input.min=key==='scale'?25:0;input.max=max;input.step=key==='scale'?5:1
   input.value=defaults[key]*100;out.value=input.value+'%'
   input.oninput=()=>{
    if(key==='scale'){
      if(!resize(input.value/100))input.value=bulb.settings.scale*100
    }else bulb.settings[key]=input.value/100
    out.value=input.value+'%';draw()
   }
   $('#settings').append(label)
 }
 $('#background').oninput=e=>document.body.style.background=e.target.value
 $('#save').onclick=()=>{
   const a=document.createElement('a')
   const payload={scene:bulb.preset(),background:$('#background').value}
   a.href=URL.createObjectURL(new Blob([JSON.stringify(payload,null,2)],{type:'application/json'}))
   a.download='Bulb.json';a.click();setTimeout(()=>URL.revokeObjectURL(a.href),30000)
 }
 $('#import').onclick=()=>$('#presetFile').click()
 $('#presetFile').onchange=async e=>{
   const file=e.target.files[0];e.target.value=''
   if(!file)return
   try{
     if(file.size>16384)throw Error()
     const {scene,background}=JSON.parse(await file.text())
     if(typeof background!=='string'||!/^#[a-f0-9]{6}$/i.test(background)||!['tide','ribbon'].includes(scene.material))throw Error()
     const [w,h]=dimensions(scene.material==='tide')
     bulb.applyPreset(scene,Math.round(w*devicePixelRatio),Math.round(h*devicePixelRatio))
     $('#material').value=scene.material
     $('#material').onchange({target:$('#material')})
     for(const input of document.querySelectorAll('#settings input')){
       input.value=bulb.settings[input.id]*100;input.parentNode.querySelector('output').value=input.value+'%'
     }
     $('#background').value=background;document.body.style.background=background
     document.querySelectorAll('.ink').forEach((ink,i)=>{
       ink.value='#'+scene.palette.slice(i*3,i*3+3).map(x=>Math.round(255*x).toString(16).padStart(2,'0')).join('')
     })
     $('#colorName').textContent='Из файла'
     for(const b of $('#swatches').children)b.setAttribute('aria-pressed','false')
     draw()
   }catch{message('Не удалось применить стиль. Проверь файл и масштаб.')}
 }
 $('#defaults').onclick=()=>{
  bulb.settings.slope=defaults.slope;showCurve()
  for(const input of document.querySelectorAll('#settings input')){input.value=defaults[input.id]*100;input.oninput()}
  $('#background').value='#050511';document.body.style.background='#050511';palette(0)
 }
 palette(0)
}
function togglePanel(){panel.hidden=!panel.hidden;wake();if(!panel.hidden)draw()}
async function boot(){
 m=await WebAssembly.compile(Uint8Array.from(atob(assets.wasm),c=>c.charCodeAt(0)))
 bulb=new Bulb($('#orb'),m,assets.vert,assets.frag)
 bulb.register('ribbon',...assets.ribbon)
 resize();configure()
 play.onclick=()=>playing?stop():start()
 $('#mute').onclick=()=>setGain(muted?restoreGain:0)
 $('#volume').oninput=e=>setGain(Number(e.target.value)/100)
 $('#tune').onclick=$('#close').onclick=togglePanel
 $('#full').onclick=async()=>{try{if(document.fullscreenElement)await document.exitFullscreen();else await document.documentElement.requestFullscreen()}catch{message('Полноэкранный режим недоступен в этом браузере')}}
 $('#open').onclick=()=>$('#file').click()
 $('#file').onchange=e=>{let f=e.target.files[0];if(f){panel.hidden=true;load('local',f,true)}e.target.value=''}
 $('#source').onchange=e=>{if(e.target.value==='local'){e.target.value=mode;$('#file').click()}else load(e.target.value,null,true)}
 $('#space').onclick=()=>{if(!panel.hidden)togglePanel();else wake()}
 seek.oninput=()=>{if(playing){seekResume=true;stop()}pos=Number(seek.value);draw()}
 seek.onchange=()=>{if(seekResume){seekResume=false;start()}}
 document.onkeydown=e=>{if(e.key==='Escape'&&!panel.hidden)togglePanel();if(e.code==='Space'&&!e.target.closest('button,input,select')){e.preventDefault();play.click()}}
 document.onpointermove=document.onpointerdown=wake
 window.onresize=()=>resize()
 document.onvisibilitychange=()=>{cancelAnimationFrame(animateId);if(!document.hidden)playing?frame():draw()}
 document.ondragover=e=>{e.preventDefault();document.body.classList.add('drag')}
 document.ondragleave=()=>document.body.classList.remove('drag')
 document.ondrop=e=>{e.preventDefault();document.body.classList.remove('drag');if(e.dataTransfer.files[0])load('local',e.dataTransfer.files[0],true)}
 $('#orb').addEventListener('webglcontextlost',()=>{stop();message('Графический контекст потерян. Перезагрузи страницу.',true)})
 load('music',null,false)
}
boot().catch(e=>{message(e.message,true);console.error(e)})


