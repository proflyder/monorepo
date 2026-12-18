#version 300 es

precision highp float;
precision highp int;

struct Params {
    vec4 data[16];
};
struct Raster {
    vec4 pos;
    vec2 ndc;
};
smooth out vec2 _vs2fs_location0;

float sq(float x) {
    return (x * x);
}

void main() {
    uint i = uint(gl_VertexID);
    Raster v = Raster(vec4(0.0), vec2(0.0));
    vec2 p = ((vec2(float(((i << 1u) & 2u)), float((i & 2u))) * 2.0) - vec2(1.0));
    v.pos = vec4(p, 0.0, 1.0);
    v.ndc = p;
    Raster _e21 = v;
    gl_Position = _e21.pos;
    _vs2fs_location0 = _e21.ndc;
    return;
}

