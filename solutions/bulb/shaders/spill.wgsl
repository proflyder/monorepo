struct Params { data: array<vec4f,16> }
@group(0) @binding(0) var<uniform> scene: Params;
struct Raster { @builtin(position) pos:vec4f, @location(0) ndc:vec2f }
@vertex fn vs_main(@builtin(vertex_index) i:u32)->Raster{
 let p=vec2f(f32((i<<1u)&2u),f32(i&2u))*2.-1.;
 var v:Raster;
 v.pos=vec4f(p,0.,1.);
 v.ndc=p;
 return v;
}
fn sq(x:f32)->f32{return x*x;}
@fragment fn fs_main(input:Raster)->@location(0) vec4f{
 let view=scene.data[0];let f=scene.data[1];let place=scene.data[4];
 let strength=scene.data[11].z;
 let amp=min(1.,view.z);let t=view.y;
 let size=1.+scene.data[11].x;
 let q=(input.ndc-place.xy)*vec2f(place.w,1.)/max(place.z*size,0.001);
 let r=length(q);
 let cold=scene.data[12].xyz;let warm=scene.data[13].xyz;let middle=scene.data[14].xyz;
 let sweep=0.5+0.5*sin(atan2(q.y,q.x)+0.23*t+1.7*f.y);
 let halo=(0.05+0.15*f.x*amp+0.04*scene.data[11].x)/(1.+sq(max(r-0.62,0.)*2.1));
 let ring=exp2(-sq((r-1.08)/0.3))*(0.04+0.09*amp);
 let pool=vec2f(q.x/2.1,(q.y+1.55)/0.3);
 let floor=exp2(-dot(pool,pool))*(0.05+0.17*amp+0.1*f.x*amp);
 let haze=0.5+0.5*sin(3.1*q.x+0.7*t+2.3*sin(1.7*q.y-0.4*t));
 let tone=mix(mix(cold,warm,sweep),middle,0.35);
 let vignette=1.-smoothstep(0.55,1.45,length(input.ndc*vec2f(0.85,1.)));
 let col=(tone*((0.6+0.4*haze)*halo+ring)+mix(middle,warm,0.4)*floor)*strength*vignette*view.w;
 return vec4f(col,0.);
}
