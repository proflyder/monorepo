struct Wave { rect: vec4f, c0: vec4f, c1: vec4f, c2: vec4f, params: vec4f, halves: array<vec4f, 40> }
@group(0) @binding(0) var<uniform> wave: Wave;
struct Raster { @builtin(position) pos: vec4f }
@vertex fn vs_main(@builtin(vertex_index) i: u32) -> Raster {
 let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2. - 1.;
 return Raster(vec4f(p, 0., 1.));
}
fn half_of(i: i32) -> f32 {
 let k = u32(clamp(i, 0, 159));
 return wave.halves[k / 4u][k % 4u];
}
fn erf(x: f32) -> f32 {
 let s = sign(x);
 let a = abs(x);
 let t = 1. / (1. + 0.3275911 * a);
 let y = 1. - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * exp(-a * a);
 return s * y;
}
fn gradient(u: f32) -> vec3f {
 if (u < 0.34) { return mix(wave.c0.rgb, wave.c2.rgb, u / 0.34); }
 if (u < 0.66) { return mix(wave.c2.rgb, wave.c1.rgb, (u - 0.34) / 0.32); }
 return mix(wave.c1.rgb, wave.c0.rgb, (u - 0.66) / 0.34);
}
@fragment fn fs_main(input: Raster) -> @location(0) vec4f {
 let dpr = wave.params.x;
 let bars = i32(wave.params.y);
 let lw = wave.params.z;
 let rect = wave.rect;
 let local = (input.pos.xy - rect.xy) / dpr;
 let width = rect.z / dpr;
 let height = rect.w / dpr;
 let sigma = 6.5;
 if (local.x < -3. * sigma || local.y < -3. * sigma || local.x > width + 3. * sigma || local.y > height + 3. * sigma) {
  discard;
 }
 let left = 3.;
 let span = width - 6.;
 let middle = height * 0.62 * 0.5;
 let step = span / f32(bars - 1);
 let nearest = i32(round((local.x - left) / step));
 var core = 0.;
 var glow = 0.;
 let dy = local.y - middle;
 for (var k = -4; k <= 4; k++) {
  let i = nearest + k;
  if (i < 0 || i >= bars) { continue; }
  let x = left + step * f32(i);
  let h = half_of(i);
  let d = length(vec2f(local.x - x, max(abs(dy) - h, 0.)));
  core = max(core, clamp((lw * 0.5 - d) * dpr + 0.5, 0., 1.));
  let gx = exp(-(local.x - x) * (local.x - x) / (2. * sigma * sigma)) / (2.5066283 * sigma);
  let gy = 0.5 * (erf((h + lw * 0.5 - dy) / (1.4142136 * sigma)) + erf((h + lw * 0.5 + dy) / (1.4142136 * sigma)));
  glow += lw * gx * gy;
 }
 let alpha = wave.params.w;
 let u = clamp((local.x - left) / span, 0., 1.);
 let ga = clamp(glow, 0., 1.) * alpha;
 let shadow = vec4f(wave.c2.rgb * ga, ga);
 let ca = core * alpha;
 let stroke = vec4f(gradient(u) * ca, ca);
 return stroke + shadow * (1. - ca);
}
