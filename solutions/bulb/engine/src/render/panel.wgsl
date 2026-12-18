struct Panel { rect: vec4f, size: vec2f, opacity: f32, pulse: f32 }
@group(0) @binding(0) var<uniform> panel: Panel;
@group(0) @binding(1) var base: texture_2d<f32>;
@group(0) @binding(2) var pulse: texture_2d<f32>;
@group(0) @binding(3) var linear: sampler;
struct Raster { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> Raster {
 let corner = vec2f(f32(i & 1u), f32((i >> 1u) & 1u));
 let px = panel.rect.xy + corner * panel.rect.zw;
 let ndc = vec2f(px.x / panel.size.x * 2. - 1., 1. - px.y / panel.size.y * 2.);
 return Raster(vec4f(ndc, 0., 1.), corner);
}
@fragment fn fs_main(input: Raster) -> @location(0) vec4f {
 let a = textureSample(base, linear, input.uv);
 let b = textureSample(pulse, linear, input.uv);
 let p = b * panel.pulse;
 return (p + a * (1. - p.a)) * panel.opacity;
}
