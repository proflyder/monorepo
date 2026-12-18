struct Params { data: array<vec4f,16> }
@group(0) @binding(0) var<uniform> scene: Params;
struct Raster { @builtin(position) pos:vec4f, @location(0) uv:vec2f }
@vertex fn vs_main(@builtin(vertex_index) i:u32)->Raster{
 let p=vec2f(f32((i<<1u)&2u),f32(i&2u))*2.-1.;
 let a=scene.data[0].x;
 let extent=min(vec2f(1.),vec2f(1./a,a));
 var v:Raster;
 v.pos=vec4f(p*extent,0.,1.);
 v.uv=p*1.46;
 return v;
}
fn rot(p:vec2f,t:f32)->vec2f{
 let s=sin(t);let c=cos(t);return vec2f(p.x*c-p.y*s,p.y*c+p.x*s);
}
fn sq(x:f32)->f32{return x*x;}
fn line(x:f32,w:f32)->f32{return 1./(1.+sq(x/w));}
fn curl(p:vec2f,center:vec2f,angle:f32,width:f32)->vec2f{
 let q=p-center;
 return center+rot(q,angle*sq(max(0.,1.-dot(q,q)*width)));
}
fn pulses(x:f32)->vec2f{
 var sum=vec2f(0.);
 for(var i=4u;i<12u;i++){
  let h=scene.data[i];
  if(h.y>0.){
   let f=h.y*sq(max(0.,1.-sq((x-h.x)/max(0.001,h.w))));
   sum+=vec2f(f,f*h.z);
  }
 }
 return sum;
}
@vertex fn vs_disc(@builtin(vertex_index) i:u32)->Raster{
 let corner=i%3u;
 let angle=f32((i/3u+min(corner,1u))%24u)*0.2617993878;
 let p=select(vec2f(cos(angle),sin(angle))*1.00864,vec2f(0.),corner==2u);
 let a=scene.data[0].x;
 return Raster(vec4f(p*min(vec2f(1.),vec2f(1./a,a)),0.,1.),p*1.46);
}
@fragment fn fs_main(input:Raster)->@location(0) vec4f{
 let view=scene.data[0];let f=scene.data[1];let detail=scene.data[2];let hit=scene.data[3];
 let user=scene.data[15];
 let amp=view.z;
 let t=view.y;
 let bass=f.x*amp; let voice=f.y*amp;
 let light=detail.w*amp; let depth=0.68+0.32*f.w*min(1.,amp);
 let cold=select(vec3f(0.19,0.96,0.84),scene.data[12].xyz,user.x>0.);
 let warm=select(vec3f(1.,0.27,0.16),scene.data[13].xyz,user.x>0.);
 let middle=select(vec3f(0.36,0.19,1.),scene.data[14].xyz,user.x>0.);
 let bloom=select(1.,user.y,user.x>0.);
 let border=select(0.52,user.z,user.x>0.);
 let motion=vec3f(scene.data[12].w,scene.data[13].w,scene.data[14].w)*amp;
 let slow=user.w;
 let surge=amp*(hit.x-hit.y);
 let tide=0.68*motion.y+0.29*motion.x;
 let tilt=0.31*sin(slow*0.59-t*0.44)+0.19*hit.w+0.18*sin(0.57*t)+0.19*detail.z+0.13*sin(t*0.83);
 let p=rot(input.uv,0.57+tilt+0.10*tide)/(1.+0.043*bass+0.044*motion.x+scene.data[11].x);
 let r=length(p);
 let n=p/max(r,0.001);
 let k=rot(n,t*0.39+0.16*tide);
 let k2=vec2f(k.x*k.x-k.y*k.y,2.*k.x*k.y);
 let k3=vec2f(dot(k2,vec2f(k.x,-k.y)),dot(k2,k.yx));
 let axis=rot(n,0.13*sin(0.72*t));
 let left=exp2(-6.4*(1.+axis.x));
 let right=exp2(-5.3*(1.-axis.x));
 let pinch=amp*(hit.x*(left-0.28*right)+hit.y*(right-0.28*left));
 let b=0.984+(0.060+0.051*tide)*k2.x+(0.051+0.027*motion.z)*k3.y+0.031*motion.x*k2.y
  -(left+right)*(0.069+0.028*sin(t*1.7))-0.103*pinch+0.031*surge*k.y;
 let d=b-r;
 let px=max(fwidth(d),0.0001);
 let focus=smoothstep(-0.72,0.88,0.77*k2.y+0.38*k3.x+0.31*sin(1.17*t)+0.38*motion.z);
 let softness=mix(0.086,0.022,focus);
 let edge=smoothstep(-0.95*softness-px,1.36*softness+px,d);
 let far=vec2f(0.32*sin(t*0.73),0.28*cos(t*0.61));
 let shell=mix(middle,mix(warm,cold,smoothstep(-0.83,0.91,n.x+0.21*sin(t))),0.68);
 let air=clamp(0.65*f.z*amp+0.35*light,0.,1.);
 let rays=select(1.,clamp(2.*user.x-1.,0.,2.),user.x>0.);
 let norm=p/mix(1.,max(0.71,b),smoothstep(0.36,1.,r));
 let q0=curl(norm,vec2f(-0.44,-0.05)+far*0.52,1.57+0.67*sin(t*0.92)+0.55*tide+0.23*surge,1.58);
 let q=curl(q0,vec2f(0.48,0.08)-far*0.46,-1.38+0.65*cos(t*0.71)-0.46*motion.x+0.31*motion.z,1.88);
 let u=clamp(q.x,-1.,1.);
 let s=0.5+0.5*u;
 let wave=pulses(s)*amp;
 let meeting=max(0.,wave.x*wave.x-wave.y*wave.y)*0.25;
 let center=(1.-u*u)*(u*(0.89+0.49*voice)+0.24*sin(t*1.13)+0.075*sin(4.8*u-1.6*t));
 let path=q.y-center-0.106*wave.y*(1.-sq(sq(u)));
 let v=rot(mix(p,q,0.39),0.82*sin(slow*0.83)+0.22+0.24*motion.y);
 let rear=v.y+0.31*sin(slow*0.85+3.9*v.x)+0.07-0.08*wave.y+0.13*tide+0.07*surge*v.x;
 let depth2=1.-sq(r/max(0.75,b));
 let z=sqrt(0.5*(depth2+sqrt(depth2*depth2+0.007)));
 let fall=0.3+0.7*z;
 let thickness=0.11+0.075*(1.-detail.x)*min(1.,amp);
 let lip=line(path,thickness);
 let caustic=smoothstep(-0.78,0.85,sin(3.8*u+0.64*t)+0.44*v.y);
 let fine=line(path,max(mix(0.017,0.004,caustic),0.68*fwidth(path)));
 let inner=line(rear,max(0.009+0.018*sq(v.x+0.24*sin(t)),0.74*fwidth(rear)));
 let side=smoothstep(-0.23,0.81,u+0.26*cos(t*0.57)+detail.z*0.45-0.19);
 let front=mix(warm,cold,side);
 let back=mix(cold,middle,0.57+0.40*sin(2.8*v.x+t));
 let trans=0.26+0.74*smoothstep(-0.21,0.23,path);
 let diffuse=mix(middle,back,0.5+0.5*cos(2.7*v.y+t*1.19));
 var col=middle*(0.04+0.17*z)+diffuse*0.105;
 col+=back*trans*(0.66*line(rear-0.13,0.24)+0.46*line(rear,0.062)+(0.42+0.34*air)*inner);
 col+=mix(middle,front,0.81)*line(path+0.16,0.23)*(0.94+0.29*voice);
 col*=1.-0.74*line(path-0.15,0.175)*fall;
 let turn=rot(q+0.16*v,-0.68+0.44*cos(slow)+0.21*motion.x);
 let sheet=length((turn+vec2f(0.11,0.35*sin(t*0.7)+0.11*motion.y))*vec2f(0.85,1.12))
       -0.78-0.081*motion.x+0.095*sin(v.x*5.6+v.y*3.1+t*1.1)+0.076*path;
 let reveal=0.47+0.53*sq(sin(t*0.72+2.4*p.y-0.61));
 let skim=mix(middle,cold,smoothstep(-0.6,0.5,p.y+0.27*sin(t)));
 col*=1.-0.46*line(sheet-0.08,0.12)*reveal;
 col+=skim*reveal*(0.29*line(sheet+0.068,0.14)+0.34*line(sheet,0.016)+0.24*line(sheet,max(0.002,fwidth(sheet)*0.66)));
 let pool=rot(p,slow*0.57+0.28*motion.z);
 let glass=pool.y+0.27*cos(pool.x*4.2-0.86*slow+0.63*motion.y)
     +0.37*sin(0.69*slow)-0.19*motion.x+0.12*sheet;
 let dye=mix(warm,cold,0.5+0.48*sin(2.8*pool.x+slow));
 let shine=fall*(0.46+0.43*sq(pool.x)+0.29*air);
 col+=dye*shine*(0.56*line(glass,0.19)+0.29*line(glass+0.073,0.038));
 col*=1.-0.31*line(glass-0.24,0.12);
 let bright=0.37+0.63*sq(sin(3.2*u+0.58*t+0.8));
 let pearl=mix(front,vec3f(1.,0.93,0.84),0.34+min(0.6,meeting));
 col+=front*(0.32*lip+0.25*line(path,0.042))*(bright+wave.x)*fall;
 col+=pearl*(fine*0.69+0.44*line(path,0.025))*(bright+wave.x+light*0.58+meeting)*fall;
 let fringe=0.015*sin(q.x*7.+t)+0.026*line(q.x-0.1,0.5);
 col+=mix(middle,pearl,0.42)*line(path+fringe+0.035,0.006)*bright*0.13;
 let rim=0.08+0.92*sq(n.x*0.82+n.y*0.54);
 col+=shell*(0.69*line(d-0.11,0.18)+0.21*line(d,softness)
      +0.27*focus*line(d-0.021,max(px,softness*0.48)))*rim;
 col*=depth;
 col=col/(1.+0.24*col);
 let cover=edge*(1.-border*(0.25+0.5*(1.-z))*(1.-0.8*lip));
 let drift=max(0.,-d);
 let wash=rot(p,0.58*sin(t*0.63)+0.32*motion.y+0.25*hit.w);
 let shore=wash.y-0.24*sin(1.17*slow)+0.14*surge;
 let bank=wash.x-0.29*cos(0.91*t);
 let near=exp2(-sq(shore/(0.31+0.14*voice+0.5*drift))-sq((wash.x-0.86+0.32*shore)/0.48));
 let distant=exp2(-sq((bank+0.48+0.36*wash.y)/(0.48+0.22*air))-sq((wash.y+0.8)/0.44));
 let glint=exp2(-sq((wash.x+0.84)/0.41)-sq((wash.y-0.42+0.19*cos(slow))/0.28));
 let fold=line(path,0.29)*line(d,0.17);
 let diffuseLight=0.064*exp2(-abs(d)*14.);
 let spill=(0.33+0.23*bass)*near+(0.17+0.26*air)*distant
          +(0.10+0.24*sq(sin(slow)))*glint+0.21*fold;
 let room=max(0.001,1.46-length(input.uv));
 let depthOut=abs(d)/(0.107+0.091*near+0.046*distant+0.027*air);
 let veil=min(1.,bloom*(diffuseLight+0.55*rays*spill*exp2(-depthOut*(0.53+0.76*depthOut)))
      *exp2(-0.33*sq(drift/room)));
 let hazeAlpha=veil*(1.-cover);
 let hazeColor=mix(shell,mix(front,dye,0.45),0.34+0.39*fold);
 let optics=select(1.,clamp(-detail.y-1.,0.,2.),detail.y<0.);
 let spark=clamp(0.55*light+0.58*hit.z*amp+0.34*air,0.,1.);
 let lens=rot(p,0.41*slow-0.2*t+0.35*sin(t*0.56)+0.18*tide);
 let along=lens.y+0.16*sin(slow*1.27);
 let lift=0.074+0.046*sin(1.45*slow)+0.049*spark;
 let arc=d+lift-0.66*along*along+0.15*along;
 let aperture=exp2(-sq(along/0.24))*smoothstep(0.44,0.82,lens.x);
 let film=aperture*(0.75+0.25*min(1.,amp))*(0.07+0.34*sq(sin(1.13*t))+0.29*spark);
 let blur=0.026+0.022*max(0.,1.-amp)+0.06*abs(along)+0.012*(1.-focus)+px;
 let ghost=film*(0.65*line(arc,blur)+0.38*line(arc+0.026,blur*1.55));
 let crossPos=lens.y-0.36*cos(slow*0.74);
 let tangent=crossPos+0.14*d;
 let hot=exp2(-sq(tangent/0.17)-sq((d-0.029)/0.041))*smoothstep(0.38,0.79,-lens.x);
 let flash=hot*(0.02+0.63*spark+0.26*sq(sq(cos(t*1.38))));
 let knot=line(path,0.078)*line(sheet,0.095);
 let focusLight=(0.09+0.69*spark)*knot*(0.54+0.67*fine+0.53*line(sheet,0.008));
 col+=mix(front,vec3f(1.),0.69)*focusLight*min(1.5,bloom*optics);
 let reflection=mix(shell,vec3f(1.),0.52);
 let fringeColor=mix(cold,warm,smoothstep(-0.032,0.023,arc));
 let mask=bloom*optics*exp2(-0.55*sq(drift/room));
 let flare=clamp(mask*(ghost+flash),0.,1.);
 let tint=mix(mix(fringeColor,reflection,0.38),reflection,clamp(hot*2.,0.,1.));
 let surface=min(col,vec3f(1.))*cover+hazeColor*hazeAlpha;
 let alpha=cover+hazeAlpha;
 return vec4f(surface+(vec3f(1.)-surface)*tint*flare,alpha+(1.-alpha)*flare)*view.w;
}









