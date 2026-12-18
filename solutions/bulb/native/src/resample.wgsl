@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var filtering: sampler;
struct Out { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@builtin(vertex_index) i:u32) -> Out {
    let p = vec2f(f32((i<<1u)&2u),f32(i&2u));
    return Out(vec4f(p*vec2f(2.,-2.)+vec2f(-1.,1.),0.,1.),p);
}
@fragment fn fs_main(in: Out) -> @location(0) vec4f {
    let pixel = fwidth(in.uv);
    let grid = vec2f(textureDimensions(scene));
    var rgb = vec3f(0.);
    if (pixel.x * grid.x > 1.) {
        let lo = (in.uv-.5*pixel)*grid;
        let hi = lo+pixel*grid;
        let start = floor(lo);
        for (var j=0;j<3;j++){
            for (var i=0;i<3;i++){
                let point = start + vec2f(f32(i),f32(j));
                let weight = max(min(hi,point+1.)-max(lo,point),vec2f(0.));
                let index = clamp(vec2i(point),vec2i(0),vec2i(grid)-1);
                rgb += weight.x*weight.y*textureLoad(scene,index,0).rgb;
            }
        }
        rgb /= (hi.x-lo.x)*(hi.y-lo.y);
    } else {
        rgb = textureSampleLevel(scene,filtering,in.uv,0.).rgb;
    }
    return vec4f(select(12.92*rgb,1.055*pow(rgb,vec3f(1./2.4))-.055,rgb>vec3f(.0031308)),1.);
}
