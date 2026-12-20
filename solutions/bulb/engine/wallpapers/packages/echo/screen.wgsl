@fragment
fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let uv = canvas_uv(pos);
    let glow = textureSample(trail, clamp_sampler, uv).rgb;
    let tone = glow / (1. + glow);
    let vignette = 1. - 0.5 * length(uv - 0.5);
    return vec4f(tone * vignette + vec3f(0.02, 0.02, 0.03), 1.);
}
