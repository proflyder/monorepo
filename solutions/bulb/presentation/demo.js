const demo=$('#demo'),canvas=$('canvas'),gl=canvas.getContext('webgl2',{alpha:false,antialias:false})
let heldTime=0,previousTime=0;let audio,master,started,offset=0,raf,running=false,mute=false,prog,frame=0
const info=$('#status').textContent
const frag=`#version 300 es
precision highp float;
out vec4 o;
uniform vec2 sz;
uniform float motion,t,amount,inertia,beat,accent;
uniform vec3 cold,warm,base;
mat2 rot(float a){return mat2(cos(a),-sin(a),sin(a),cos(a));}
float sq(float x){return x*x;}
float band(float x,float w){return 1./(1.+sq(x/w));}
void main(){
vec2 p=(gl_FragCoord.xy*2.-sz)/min(sz.x,sz.y)*1.19;
float a=motion*.56;
p=rot(.21*sin(.69*a))*p;
float r=length(p);
vec2 n=p/max(.001,r);
float rad=.91+.044*sin(a*2.)*(n.x*n.x-n.y*n.y)+.058*n.y*(3.*n.x*n.x-n.y*n.y)*cos(a*1.7)+.025*beat;
float d=rad-r-.14*pow(max(0.,dot(n,vec2(-.8,.6))),12.)*(.6+beat);
vec3 bg=vec3(.012,.016,.062);
vec3 c=bg;
if(d>-.16){
vec2 q=rot(1.9*exp(-2.*r*r)+.56*sin(a*.73)+.26*beat)*p;
vec2 center=vec2(-.34+.18*sin(.83*a),.14*cos(a));
q=center+rot(-1.95*exp(-4.1*dot(q-center,q-center)))*(q-center);
float u=q.x,v=q.y;
float phase=fract(t/1.25);
float s=.5+.53*u;
float pulse=band(s-phase*1.65,.105+.07*inertia)*amount;
float f=v-.27*sin(3.7*u+1.1*sin(a*1.37))-.13*cos(2.*a+u*4.)-.13*pulse;
float g=v+.29*cos(3.*u-a)-.19;
float mask=smoothstep(-.014,.008,d);
vec3 side=mix(warm,cold,smoothstep(-.48,.57,u+.48*v+.24*cos(a)));
c+=side*.09*band(d,.042);
vec3 inside=base*(.38+.32*band(g,.49));
inside+=side*(.17+.33*band(d,.12))*smoothstep(-.05,.4,r);
inside+=warm*(.53+.13*sin(a))*band(f+.13,.19)*smoothstep(.68,-.57,u);
inside+=cold*.52*band(g-.12,.24)*smoothstep(-.46,.66,u);
inside*=1.-.61*band(f-.18,.18);
inside+=mix(side,vec3(1.,.91,.86),.33)*(.22*band(f,.068)+(.11+.27*pulse+.13*accent)*band(f,.008))*(.62+.38*cos(u*4.+a));
inside+=cold*(.15*band(g,.036)+.14*band(g,.006))*smoothstep(-.7,.41,u);
inside+=side*(.13+.11*sin(n.y*5.+a))*band(d,.011);
c+=mask*inside;
}
o=vec4(c,1.);
}`.replace('smoothstep(.68,-.57,u)','(1.-smoothstep(-.57,.68,u))')
function initGL(){
prog=gl.createProgram()
for(const [type,src] of [[gl.VERTEX_SHADER,'#version 300 es\nvoid main(){gl_Position=vec4(gl_VertexID==1?3.:-1.,gl_VertexID==2?3.:-1.,0.,1.);}'],[gl.FRAGMENT_SHADER,frag]]){
const sh=gl.createShader(type);gl.shaderSource(sh,src);gl.compileShader(sh);if(!gl.getShaderParameter(sh,gl.COMPILE_STATUS))throw Error(gl.getShaderInfoLog(sh));gl.attachShader(prog,sh)}
gl.linkProgram(prog);if(!gl.getProgramParameter(prog,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(prog));gl.useProgram(prog)
}
const palettes=[[[.26,.98,.88],[1.,.39,.34],[.18,.16,.54]],[[.72,.81,1],[.72,.26,.98],[.22,.12,.55]],[[1,.73,.29],[1,.19,.32],[.52,.15,.21]],[[.25,1,.83],[.21,.56,1],[.04,.26,.42]]]
function draw(t){
let scale=+$('#quality').value/100,w=Math.round(canvas.clientWidth*devicePixelRatio*scale),h=Math.round(canvas.clientHeight*devicePixelRatio*scale)
if(!w||!h)return
if(w*h>33554432||Math.max(w,h)>gl.getParameter(gl.MAX_RENDERBUFFER_SIZE)){ $('#status').textContent='Запрошенная сетка слишком велика для этого эскиза. Уменьши масштаб.';return}
$('#status').textContent=info
if(canvas.width!==w||canvas.height!==h){canvas.width=w;canvas.height=h;gl.viewport(0,0,w,h)}
$('#render').textContent=Math.round(scale*100)+'% · '+w+'×'+h
let amp=+$('#intensity').value/100,k=+$('#smooth').value/100
let dt=t%1.25,hit=x=>x<0?0:Math.exp(-x/(.09+.21*k))
const loc=n=>gl.getUniformLocation(prog,n)
gl.uniform2f(loc('sz'),w,h)
if(amp>0)heldTime+=Math.max(0,t-previousTime);previousTime=t;Object.entries({motion:heldTime,amount:amp,t:t,inertia:k,beat:amp*(hit(dt)+.66*hit(dt-.78)),accent:amp*hit(t%.3125)}).forEach(([n,v])=>gl.uniform1f(loc(n),v))
;['cold','warm','base'].forEach((n,i)=>gl.uniform3fv(loc(n),palettes[palette][i]))
gl.drawArrays(gl.TRIANGLES,0,3)
}
function prepareAudio(){
audio=new AudioContext();master=audio.createGain();master.gain.value=mute?0:.47;master.connect(audio.destination)
const rate=24000,b=audio.createBuffer(1,rate*20,rate),y=b.getChannelData(0)
const notes=[[38,45,53,60,64],[34,41,50,57,60],[41,48,55,57,64],[36,43,52,55,62]]
function note(start,m,len,vol,dec,attack,kick=false){
const hz=440*2**((m-69)/12),p=Math.round(start*rate)
for(let i=0;i<len*rate;i++){const t=i/rate,v=2*Math.PI*hz*t
y[(p+i)%y.length]+=vol*Math.min(1,t/attack)*Math.exp(-t*dec)*Math.min(1,(len-t)*12)*(kick?Math.sin(v+12*(1-Math.exp(-t*45))):(.73*Math.sin(v)+.2*Math.sin(v*1.003)+.07*Math.sin(2*v)))}
}
for(let j=0;j<8;j++){const chord=notes[j%4],at=j*2.5
chord.forEach((m,i)=>note(at,m,3.8,i?.11:.21,.77,.22))
for(let i=0;i<8;i++){let m=chord[[2,4,3,1,4,3,2,3][i]]+12;note(at+i*.3125,m,1.25,.104,4.6,.009);note(at+i*.3125+.46875,m,1,.032,5,.02)}
for(let i=0;i<2;i++){note(at+i*1.25,33,.6,.47,9,.004,true);note(at+i*1.25+.78,33,.44,.31,10,.004,true)}}
const source=audio.createBufferSource();source.buffer=b;source.loop=true;source.connect(master);source.start();started=audio.currentTime
}
function now(){return audio?audio.currentTime-started:offset+performance.now()/1000-started}
function loop(){if(!running)return;frame=now();draw(frame);raf=requestAnimationFrame(loop)}
function toggle(){
running=!running
if(running){if(!audio){started=performance.now()/1000;try{prepareAudio()}catch(e){console.warn(e)}}audio?.resume();loop()}
else{cancelAnimationFrame(raf);audio?.suspend();offset=frame}
$('#play').textContent=running?'Пауза':'Продолжить'
}
$('.launch').onclick=()=>{
demo.showModal()
try{if(!gl)throw Error('WebGL2');if(!prog)initGL()}catch(e){$('#status').textContent='WebGL 2 недоступен. Для эскиза нужен браузер с аппаратным ускорением.';$('.stage').style.background='url(concept.png) center/contain no-repeat';$('.controls').hidden=true;$('#play').disabled=true;$('#sound').disabled=true;return}
if(matchMedia('(prefers-reduced-motion: reduce)').matches){draw(0);$('#play').textContent='Начать'}else toggle()
}
$('#play').onclick=toggle
$('#sound').onclick=()=>{mute=!mute;if(master)master.gain.setTargetAtTime(mute?0:.47,audio.currentTime,.025);$('#sound').textContent=mute?'Со звуком':'Без звука'}
demo.onclose=()=>{if(running)toggle();audio?.close();audio=master=null;offset=frame=heldTime=previousTime=0}
function update(){if(demo.open&&!running&&prog)draw(frame)}
demo.addEventListener('input',update);demo.addEventListener('click',update);window.addEventListener('resize',update)
document.addEventListener('visibilitychange',()=>{if(document.hidden&&running)toggle()})
