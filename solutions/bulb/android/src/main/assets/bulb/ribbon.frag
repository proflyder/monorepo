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
layout(std140) uniform Params_block_0Fragment { Params _group_0_binding_0_fs; };

smooth in vec2 _vs2fs_location0;
layout(location = 0) out vec4 _fs2p_location0;

float band(float d, float w) {
    float u = (d / w);
    return (1.0 / (1.0 + (u * u)));
}

void main() {
    Raster input_ = Raster(gl_FragCoord, _vs2fs_location0);
    vec2 v = vec2(0.0);
    uint i = 4u;
    vec4 a = _group_0_binding_0_fs.data[0];
    vec4 f = _group_0_binding_0_fs.data[1];
    float t = a.y;
    float x = input_.uv.x;
    float s = (0.5 + (0.5 * x));
    bool loop_init = true;
    while(true) {
        if (!loop_init) {
            uint _e51 = i;
            i = (_e51 + 1u);
        }
        loop_init = false;
        uint _e21 = i;
        if ((_e21 < 12u)) {
        } else {
            break;
        }
        {
            uint _e26 = i;
            vec4 h = _group_0_binding_0_fs.data[_e26];
            if ((h.y > 0.0)) {
                float u_1 = ((s - h.x) / h.w);
                float g = max(0.0, (1.0 - (u_1 * u_1)));
                vec2 _e41 = v;
                v = (_e41 + (((vec2(1.0, h.z) * g) * g) * h.y));
            }
        }
    }
    vec4 _e56 = _group_0_binding_0_fs.data[3];
    vec2 tap = _e56.xy;
    float _e78 = v.y;
    float y = (((input_.uv.y * max(1.0, (0.83 / a.x))) + 0.1) - (a.z * (((0.24 * f.y) * sin(((6.283 * s) + t))) + (0.12 * _e78))));
    float foam = _group_0_binding_0_fs.data[2].w;
    vec4 _e92 = _group_0_binding_0_fs.data[12];
    vec3 cold = _e92.xyz;
    vec4 _e97 = _group_0_binding_0_fs.data[13];
    vec3 warm = _e97.xyz;
    vec4 _e102 = _group_0_binding_0_fs.data[14];
    vec3 mid = _e102.xyz;
    vec3 base = mix(warm, cold, smoothstep(-0.9, 0.9, (x + (0.3 * cos((t * 0.72))))));
    float low = ((y + (0.125 * sin(((t * 1.2) + (3.7 * x))))) - (0.029 * sin(((5.1 * x) - (0.85 * t)))));
    float wave = (((y - (0.1 * cos(((t * 1.23) - (3.5 * x))))) + (0.06 * sin(((7.0 * x) + t)))) - ((0.06 * a.z) * (tap.x - tap.y)));
    vec3 light = mix(mid, base, (0.66 + (0.29 * cos(((5.2 * x) + (1.14 * t))))));
    float dx = fwidth(y);
    float weave = (0.44 + (0.56 * smoothstep(-0.028, 0.09, low)));
    float _e177 = band(wave, (0.005 + dx));
    float _e180 = v.x;
    float peak = (a.z * (((0.5 * _e180) + (0.15 * foam)) + (0.22 * f.z)));
    float _e194 = band((low - 0.04), 0.16);
    float _e197 = band(low, 0.054);
    float _e200 = band(low, (dx + 0.004));
    vec3 back = ((mid * _e194) + (light * (_e197 + (0.35 * _e200))));
    float _e209 = band((wave + 0.03), 0.12);
    float _e212 = band(wave, 0.023);
    vec3 front = ((light * _e209) + (base * _e212));
    float _e219 = _group_0_binding_0_fs.data[15].y;
    float _e221 = band(y, 0.31);
    float glow = (_e219 * _e221);
    float _e229 = band(wave, 0.22);
    vec3 col = (((((0.23 * base) * glow) + (back * (1.0 - ((0.83 * weave) * _e229)))) + ((front * weave) * (1.0 + peak))) + ((_e177 * mix(base, vec3(1.0), 0.5)) * (0.4 + peak)));
    float _e261 = _group_0_binding_0_fs.data[15].z;
    float opacity = (((1.0 - smoothstep(0.58, 0.88, abs(y))) * a.w) * (1.0 - (0.38 * _e261)));
    vec3 rgb = ((col / (vec3(1.0) + (0.48 * col))) * opacity);
    _fs2p_location0 = vec4(rgb, max(rgb.x, max(rgb.y, rgb.z)));
    return;
}

