struct Wallpaper {
    resolution: vec2f,
    time: f32,
    dpr: f32,
    levels: vec4f,
    pulse: vec4f,
    accent: vec4f,
    bands: array<vec4f, 16>,
}

@group(0) @binding(0) var<uniform> wallpaper: Wallpaper;

@vertex
fn wallpaper_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2. - 1.;
    return vec4f(p, 0., 1.);
}

fn band(i: u32) -> f32 {
    let k = min(i, 63u);
    return wallpaper.bands[k / 4u][k % 4u];
}
