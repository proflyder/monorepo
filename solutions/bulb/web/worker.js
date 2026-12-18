function drift(){
 const hz=48000,pcm=new Float32Array(hz*40)
 let seed=17
 const rand=()=>{seed=(Math.imul(1664525,seed)+1013904223)>>>0;return seed/2147483648-1}
 function note(at,m,length,level,decay,attack,kind){
   const pos=Math.round(at*hz),w=2*Math.PI*440*2**((m-69)/12)
   let prev=0
   for(let i=0;i<length*hz&&pos+i<pcm.length;i++){
     const t=i/hz,p=w*t
     let a=level*Math.min(1,t/attack)*Math.exp(-decay*t)*Math.min(1,(length-t)*14)
     let y=0
     if(kind==='bass')y=Math.sin(p+13*(1-Math.exp(-t*53)))
     else if(kind==='hat'){let x=rand();y=(x-prev)*.7;prev=x}
     else if(kind==='pad')y=.52*Math.sin(p+.25*Math.sin(5*t))+.34*Math.sin(p*1.005)+.14*Math.sin(2*p)
     else y=.71*Math.sin(p+Math.exp(-t*6)*.48*Math.sin(2.01*p))+.22*Math.sin(2.002*p)+.07*Math.sin(3.02*p)
     pcm[pos+i]+=a*y
   }
 }
 const chords=[[38,45,53,60,64],[34,41,53,57,60],[41,48,55,57,64],[36,43,52,55,62]]
 for(let j=0;j<16;j++){
   const ch=chords[j%4],at=j*2.5+.05
   ch.forEach((m,i)=>note(at+i*.035,m,4,i?.093:.15,.52,.31,'pad'))
   const full=j>=4&&j<14&&j!==8
   if(j>0&&j!==8&&j<15){
     for(const offset of full?[0,.9375,1.25,2.03]:[0,1.25]){
       note(at+offset,32,.55,offset%1.25?.31:.49,8,.006,'bass')
     }
     note(at,ch[0]-12,1.6,.115,1.7,.06,'pad')
   }
   for(let k=0;k<8;k++){
     const when=at+k*.3125
     if(full&&k%2)note(when,0,.12,.048,45,.002,'hat')
     if(!full&&k%2)continue
     const m=ch[[2,3,4,2,3,1,4,3][(k+j)%8]]+(k%3?12:0)
     note(when,m,1.9,.103,3.1,.012)
     note(when+.46875,m,1.6,.042,3.5,.018)
   }
 }
 for(let i=0;i<pcm.length;i++)pcm[i]=Math.tanh(pcm[i])*Math.min(1,(pcm.length-i)/(hz*1.8))
 return pcm
}
let w,input,features
onmessage=({data})=>{
 try{
 if(data.module){
   w=new WebAssembly.Instance(data.module).exports
   input=w.init_audio(data.rate)
   if(!input)throw Error('Нужна частота 44,1 или 48 кГц')
   features=w.features()
   if(data.synth){const song=drift();postMessage({song},[song.buffer])}
   else postMessage({ready:true})
   return
 }
 const {left,right}=data
 const pcm=new Float32Array(w.memory.buffer,input,9600)
 const output=new Float32Array(Math.ceil(left.length/441+1)*10)
 const levels=new Float32Array(output.length/10)
 let at=0
 for(let i=0;i<left.length;i+=4800){
   const n=Math.min(4800,left.length-i)
   pcm.set(left.subarray(i,i+n));pcm.set((right||left).subarray(i,i+n),4800)
   let count=w.analyze(n)*10
   levels.set(new Float32Array(w.memory.buffer,w.levels(),count/10),at/10)
   output.set(new Float32Array(w.memory.buffer,features,count),at);at+=count
 }
 postMessage({output:output.subarray(0,at),levels:levels.subarray(0,at/10)},[output.buffer,levels.buffer])
 }catch(e){postMessage({error:e.message})}
}
