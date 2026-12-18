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
layout(std140) uniform Params_block_0Vertex { Params _group_0_binding_0_vs; };

smooth out vec2 _vs2fs_location0;

vec2 rot(vec2 p, float t) {
    float s = sin(t);
    float c = cos(t);
    return vec2(((p.x * c) - (p.y * s)), ((p.y * c) + (p.x * s)));
}

float sq(float x) {
    return (x * x);
}

float line(float x_1, float w) {
    float _e3 = sq((x_1 / w));
    return (1.0 / (1.0 + _e3));
}

vec2 curl(vec2 p_1, vec2 center, float angle, float width) {
    vec2 q = (p_1 - center);
    float _e11 = sq(max(0.0, (1.0 - (dot(q, q) * width))));
    vec2 _e13 = rot(q, (angle * _e11));
    return (center + _e13);
}

vec2 pulses(float x_2) {
    vec2 sum = vec2(0.0);
    uint i_2 = 4u;
    bool loop_init = true;
    while(true) {
        if (!loop_init) {
            uint _e37 = i_2;
            i_2 = (_e37 + 1u);
        }
        loop_init = false;
        uint _e6 = i_2;
        if ((_e6 < 12u)) {
        } else {
            break;
        }
        {
            uint _e11 = i_2;
            vec4 h = _group_0_binding_0_vs.data[_e11];
            if ((h.y > 0.0)) {
                float _e24 = sq(((x_2 - h.x) / max(0.001, h.w)));
                float _e29 = sq(max(0.0, (1.0 - _e24)));
                float f = (h.y * _e29);
                vec2 _e31 = sum;
                sum = (_e31 + vec2(f, (f * h.z)));
            }
        }
    }
    vec2 _e39 = sum;
    return _e39;
}

void main() {
    uint i_1 = uint(gl_VertexID);
    uint corner = (i_1 - 3u * (i_1 / 3u));
    uint _e7 = ((i_1 / 3u) + min(corner, 1u));
    float angle_1 = (float((_e7 - 24u * (_e7 / 24u))) * 0.2617994);
    vec2 p_2 = ((corner == 2u) ? vec2(0.0) : (vec2(cos(angle_1), sin(angle_1)) * 1.00864));
    float a = _group_0_binding_0_vs.data[0].x;
    Raster _tmp_return = Raster(vec4((p_2 * min(vec2(1.0), vec2((1.0 / a), a))), 0.0, 1.0), (p_2 * 1.46));
    gl_Position = _tmp_return.pos;
    _vs2fs_location0 = _tmp_return.uv;
    return;
}

