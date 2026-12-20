struct Stage { size: vec2f, opacity: f32, scale: f32, black: f32, pad0: f32, pad1: f32, pad2: f32 }
@group(0) @binding(0) var<uniform> stage: Stage;
struct Raster { @builtin(position) pos: vec4f }
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> Raster {
 let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2. - 1.;
 return Raster(vec4f(p, 0., 1.));
}
fn rgb(r: f32, g: f32, b: f32) -> vec3f { return vec3f(r, g, b) / 255.; }
fn ellipse(p: vec2f, box_min: vec2f, box_size: vec2f, at: vec2f, radius: vec2f) -> f32 {
 let c = box_min + at * box_size;
 return length((p - c) / (radius * box_size));
}
fn fade(d: f32, color: vec3f, alpha: f32, mid: f32, mid_color: vec3f, mid_alpha: f32, end: f32) -> vec4f {
 if (mid <= 0.) {
  let t = clamp(d / end, 0., 1.);
  let a = alpha * (1. - t);
  return vec4f(color * a, a);
 }
 if (d < mid) {
  let t = d / mid;
  let p0 = vec4f(color * alpha, alpha);
  let p1 = vec4f(mid_color * mid_alpha, mid_alpha);
  return mix(p0, p1, t);
 }
 let t = clamp((d - mid) / (end - mid), 0., 1.);
 let a = mid_alpha * (1. - t);
 return vec4f(mid_color * a, a);
}
fn over(dst: vec3f, src: vec4f) -> vec3f { return src.rgb + dst * (1. - src.a); }
@fragment fn fs_background(input: Raster) -> @location(0) vec4f {
 let p = input.pos.xy;
 let size = stage.size;
 if (stage.black > 0.5) { return vec4f(0., 0., 0., 1.); }
 let d = ellipse(p, vec2f(0.), size, vec2f(0.5, 0.38), vec2f(0.74, 0.84));
 var col: vec3f;
 if (d < 0.42) {
  col = mix(rgb(18., 10., 40.), rgb(8., 4., 19.), d / 0.42);
 } else {
  col = mix(rgb(8., 4., 19.), rgb(4., 2., 10.), clamp((d - 0.42) / 0.58, 0., 1.));
 }
 let center = size * 0.5;
 let q = center + (p - center) / stage.scale;
 let bmin = -0.12 * size;
 let bsize = 1.24 * size;
 var bg = vec3f(0.);
 var ba = 0.;
 let g4 = fade(ellipse(q, bmin, bsize, vec2f(0.5, 0.34), vec2f(0.58, 0.48)), rgb(61., 28., 145.), 0.18, 0., vec3f(0.), 0., 0.70);
 let g3 = fade(ellipse(q, bmin, bsize, vec2f(0.62, 0.43), vec2f(0.26, 0.34)), rgb(200., 131., 255.), 0.15, 0., vec3f(0.), 0., 0.72);
 let g2 = fade(ellipse(q, bmin, bsize, vec2f(0.39, 0.46), vec2f(0.24, 0.30)), rgb(58., 228., 220.), 0.13, 0., vec3f(0.), 0., 0.72);
 let g1 = fade(ellipse(q, bmin, bsize, vec2f(0.5, 0.35), vec2f(0.34, 0.42)), rgb(121., 76., 255.), 0.34, 0.42, rgb(83., 44., 205.), 0.15, 0.74);
 for (var k = 0; k < 4; k++) {
  var g = g4;
  if (k == 1) { g = g3; }
  if (k == 2) { g = g2; }
  if (k == 3) { g = g1; }
  bg = g.rgb + bg * (1. - g.a);
  ba = g.a + ba * (1. - g.a);
 }
 col = over(col, vec4f(bg, ba) * stage.opacity);
 return vec4f(col, 1.);
}
@fragment fn fs_vignette(input: Raster) -> @location(0) vec4f {
 let d = ellipse(input.pos.xy, vec2f(0.), stage.size, vec2f(0.5, 0.42), vec2f(0.72, 0.78));
 let a = 0.5 * clamp((d - 0.42) / 0.58, 0., 1.);
 return vec4f(rgb(2., 1., 7.) * a, a);
}
