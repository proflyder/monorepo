@fragment
fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let uv = canvas_uv(pos);
    let previous = textureSample(trail, clamp_sampler, uv + params.drift).rgb * params.decay;
    let aspect = canvas.x / canvas.y;
    let t = wallpaper.pulse.w;
    let centre = vec2f(0.5 + 0.25 * cos(t * 0.7), 0.5 + 0.2 * sin(t * 1.3));
    let d = length((uv - centre) * vec2f(aspect, 1.));
    let radius = 0.04 + wallpaper.levels.x * 0.12 + wallpaper.pulse.x * 0.05;
    let ring = 1. - smoothstep(radius * 0.6, radius, d);
    let jitter = textureSample(grain, repeat_sampler, uv * 4. + vec2f(t * 0.1, 0.)).r;
    let fresh = params.color * ring * (0.6 + 0.4 * jitter);
    return vec4f(max(previous, fresh), 1.);
}
