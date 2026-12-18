struct Params { data: array<vec4f,16> }
@group(0) @binding(0) var<uniform> scene:Params;
struct Raster { @builtin(position) pos:vec4f, @location(0) uv:vec2f }
@vertex fn vs_main(@builtin(vertex_index) id:u32)->Raster{
 let xy=vec2f(f32((id<<1u)&2u),f32(id&2u))*2.-1.;
 return Raster(vec4f(xy,0.,1.),xy);
}
fn band(d:f32,w:f32)->f32 {let u=d/w;return 1./(1.+u*u);}
@fragment fn fs_main(input:Raster)->@location(0) vec4f{
 let a=scene.data[0];
 let f=scene.data[1];
 let t=a.y;
 let x=input.uv.x;let s=0.5+0.5*x;
 var v=vec2f(0.);
 for(var i=4u;i<12u;i++){
  let h=scene.data[i];
  if(h.y>0.){
    let u=(s-h.x)/h.w;
    let g=max(0.,1.-u*u);
    v+=vec2f(1.,h.z)*g*g*h.y;
  }
 }
 let tap=scene.data[3].xy;
 let y=input.uv.y*max(1.,0.83/a.x)+0.10-a.z*(0.24*f.y*sin(6.283*s+t)+0.12*v.y);
 let foam=scene.data[2].w;
 let cold=scene.data[12].xyz;let warm=scene.data[13].xyz;let mid=scene.data[14].xyz;
 let base=mix(warm,cold,smoothstep(-0.9,0.9,x+0.3*cos(t*0.72)));
 let low=y+0.125*sin(t*1.2+3.7*x)-0.029*sin(5.1*x-0.85*t);
 let wave=y-0.10*cos(t*1.23-3.5*x)+0.06*sin(7.*x+t)-0.06*a.z*(tap.x-tap.y);
 let light=mix(mid,base,0.66+0.29*cos(5.2*x+1.14*t));
 let dx=fwidth(y);
 let weave=0.44+0.56*smoothstep(-0.028,0.09,low);
 let fil=band(wave,0.005+dx);
 let peak=a.z*(0.5*v.x+0.15*foam+0.22*f.z);
 let back=mid*band(low-0.04,0.16)+light*(band(low,0.054)+0.35*band(low,dx+0.004));
 let front=light*band(wave+0.03,0.12)+base*band(wave,0.023);
 let glow=scene.data[15].y*band(y,0.31);
 let col=0.23*base*glow+back*(1.-0.83*weave*band(wave,0.22))+front*weave*(1.+peak)+fil*mix(base,vec3f(1.),0.5)*(0.4+peak);
 let opacity=(1.-smoothstep(0.58,0.88,abs(y)))*a.w*(1.-0.38*scene.data[15].z);
 let rgb=col/(1.+0.48*col)*opacity;
 return vec4f(rgb,max(rgb.x,max(rgb.y,rgb.z)));
}
