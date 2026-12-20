@fragment
fn fs_main(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let uv = pos.xy / wallpaper.resolution;
    let aspect = wallpaper.resolution.x / wallpaper.resolution.y;
    let p = (uv - vec2f(0.5, 0.45)) * vec2f(aspect, 1.);
    let t = wallpaper.time * 0.07;
    let low = wallpaper.levels.y;
    let beat = wallpaper.pulse.x;
    let swirl = sin(3. * p.x + t * 2.3 + sin(2.1 * p.y - t)) + sin(4. * p.y - t * 1.7);
    let glow = 0.18 / (0.25 + length(p) * (2.2 - 0.6 * low - 0.3 * beat));
    let column = band(u32(clamp(uv.x, 0., 1.) * 63.));
    let floor = smoothstep(0.02, 0., abs(1. - uv.y - column * 0.35) - 0.002) * step(0.6, uv.y);
    let base = mix(vec3f(0.02, 0.02, 0.05), wallpaper.accent.rgb * 0.35, 0.5 + 0.5 * swirl * 0.4);
    let color = base * (0.35 + glow) + wallpaper.accent.rgb * (glow * 0.4 + floor * 0.5);
    return vec4f(color, 1.);
}
