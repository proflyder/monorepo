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
layout(std140) uniform Params_block_0Fragment { Params _group_0_binding_0_fs; };

smooth in vec2 _vs2fs_location0;
layout(location = 0) out vec4 _fs2p_location0;

float sq(float x) {
    return (x * x);
}

void main() {
    Raster input_ = Raster(gl_FragCoord, _vs2fs_location0);
    vec4 view = _group_0_binding_0_fs.data[0];
    vec4 f = _group_0_binding_0_fs.data[1];
    vec4 place = _group_0_binding_0_fs.data[4];
    float strength = _group_0_binding_0_fs.data[11].z;
    float amp = min(1.0, view.z);
    float t = view.y;
    float _e26 = _group_0_binding_0_fs.data[11].x;
    float size = (1.0 + _e26);
    vec2 q = (((input_.ndc - place.xy) * vec2(place.w, 1.0)) / vec2(max((place.z * size), 0.001)));
    float r = length(q);
    vec4 _e46 = _group_0_binding_0_fs.data[12];
    vec3 cold = _e46.xyz;
    vec4 _e51 = _group_0_binding_0_fs.data[13];
    vec3 warm = _e51.xyz;
    vec4 _e56 = _group_0_binding_0_fs.data[14];
    vec3 middle = _e56.xyz;
    float sweep = (0.5 + (0.5 * sin(((atan(q.y, q.x) + (0.23 * t)) + (1.7 * f.y)))));
    float _e83 = _group_0_binding_0_fs.data[11].x;
    float _e93 = sq((max((r - 0.62), 0.0) * 2.1));
    float halo = (((0.05 + ((0.15 * f.x) * amp)) + (0.04 * _e83)) / (1.0 + _e93));
    float _e101 = sq(((r - 1.08) / 0.3));
    float ring = (exp2(-(_e101)) * (0.04 + (0.09 * amp)));
    vec2 pool = vec2((q.x / 2.1), ((q.y + 1.55) / 0.3));
    float floor_ = (exp2(-(dot(pool, pool))) * ((0.05 + (0.17 * amp)) + ((0.1 * f.x) * amp)));
    float haze = (0.5 + (0.5 * sin((((3.1 * q.x) + (0.7 * t)) + (2.3 * sin(((1.7 * q.y) - (0.4 * t))))))));
    vec3 tone = mix(mix(cold, warm, sweep), middle, 0.35);
    float vignette = (1.0 - smoothstep(0.55, 1.45, length((input_.ndc * vec2(0.85, 1.0)))));
    vec3 col = (((((tone * (((0.6 + (0.4 * haze)) * halo) + ring)) + (mix(middle, warm, 0.4) * floor_)) * strength) * vignette) * view.w);
    _fs2p_location0 = vec4(col, 0.0);
    return;
}

