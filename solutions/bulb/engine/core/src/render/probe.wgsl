struct Row {
    x: u32,
    y: u32,
    width: u32,
    word: u32,
}

@group(0) @binding(0) var source: texture_storage_2d<FORMAT, read>;
@group(0) @binding(1) var<storage, read> rows: array<Row>;
@group(0) @binding(2) var<storage, read_write> out: array<u32>;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    return vec4<f32>(p * 2. - 1., 0., 1.);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let col = u32(pos.x);
    let r = rows[u32(pos.y)];
    if col < r.width {
        let c = textureLoad(source, vec2<u32>(r.x + col, r.y));
        out[r.word + col] = pack4x8unorm(c);
    }
    return vec4<f32>(0.);
}
