fn curtain(x: f32, t: f32, k: f32) -> f32 {
    let wave = sin(x * 3.1 + t * 1.7 + k) * 0.08 + sin(x * 7.3 - t * 1.1 + k * 2.) * 0.03;
    return 0.55 + k * 0.08 + wave;
}

@fragment
fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let uv = canvas_uv(pos);
    let t = wallpaper.pulse.w * params.speed * 10.;
    let grain = textureSample(grain, repeat_sampler, pos.xy / 128.).r;
    var color = vec3f(0.01, 0.015, 0.04) * (1. - uv.y * 0.6);
    for (var i = 0u; i < 3u; i++) {
        let k = f32(i);
        let energy = band(i * 12u + 4u);
        let edge = curtain(uv.x, t, k);
        let d = (1. - uv.y) - edge;
        let height = 0.18 + energy * 0.25 + wallpaper.levels.y * 0.1;
        let body = (1. - smoothstep(0., height, d)) * smoothstep(-0.02, 0.01, d);
        let hue = mix(params.tint, params.glow, k / 2.);
        color += hue * body * (0.35 + energy * 0.9);
    }
    color += vec3f(grain * 0.025);
    color *= 1. + wallpaper.pulse.x * 0.25;
    return vec4f(color, 1.);
}
