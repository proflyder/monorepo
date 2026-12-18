#version 300 es

precision highp float;
precision highp int;

struct Params {
    vec4 data[16];
};
struct Raster {
    vec4 pos;
    vec2 uv;
};
smooth out vec2 _vs2fs_location0;

float band(float d, float w) {
    float u = (d / w);
    return (1.0 / (1.0 + (u * u)));
}

void main() {
    uint id = uint(gl_VertexID);
    vec2 xy = ((vec2(float(((id << 1u) & 2u)), float((id & 2u))) * 2.0) - vec2(1.0));
    Raster _tmp_return = Raster(vec4(xy, 0.0, 1.0), xy);
    gl_Position = _tmp_return.pos;
    _vs2fs_location0 = _tmp_return.uv;
    return;
}

