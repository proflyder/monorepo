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
            vec4 h = _group_0_binding_0_fs.data[_e11];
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
    Raster input_ = Raster(gl_FragCoord, _vs2fs_location0);
    vec3 col = vec3(0.0);
    vec4 view = _group_0_binding_0_fs.data[0];
    vec4 f_1 = _group_0_binding_0_fs.data[1];
    vec4 detail = _group_0_binding_0_fs.data[2];
    vec4 hit = _group_0_binding_0_fs.data[3];
    vec4 user = _group_0_binding_0_fs.data[15];
    float amp = view.z;
    float t_1 = view.y;
    float bass = (f_1.x * amp);
    float voice = (f_1.y * amp);
    float light = (detail.w * amp);
    float depth = (0.68 + ((0.32 * f_1.w) * min(1.0, amp)));
    vec4 _e44 = _group_0_binding_0_fs.data[12];
    vec3 cold = ((user.x > 0.0) ? _e44.xyz : vec3(0.19, 0.96, 0.84));
    vec4 _e57 = _group_0_binding_0_fs.data[13];
    vec3 warm = ((user.x > 0.0) ? _e57.xyz : vec3(1.0, 0.27, 0.16));
    vec4 _e70 = _group_0_binding_0_fs.data[14];
    vec3 middle = ((user.x > 0.0) ? _e70.xyz : vec3(0.36, 0.19, 1.0));
    float bloom = ((user.x > 0.0) ? user.y : 1.0);
    float border = ((user.x > 0.0) ? user.z : 0.52);
    float _e92 = _group_0_binding_0_fs.data[12].w;
    float _e97 = _group_0_binding_0_fs.data[13].w;
    float _e102 = _group_0_binding_0_fs.data[14].w;
    vec3 motion = (vec3(_e92, _e97, _e102) * amp);
    float slow = user.w;
    float surge = (amp * (hit.x - hit.y));
    float tide = ((0.68 * motion.y) + (0.29 * motion.x));
    float tilt = (((((0.31 * sin(((slow * 0.59) - (t_1 * 0.44)))) + (0.19 * hit.w)) + (0.18 * sin((0.57 * t_1)))) + (0.19 * detail.z)) + (0.13 * sin((t_1 * 0.83))));
    vec2 _e151 = rot(input_.uv, ((0.57 + tilt) + (0.1 * tide)));
    float _e164 = _group_0_binding_0_fs.data[11].x;
    vec2 p_2 = (_e151 / vec2((((1.0 + (0.043 * bass)) + (0.044 * motion.x)) + _e164)));
    float r = length(p_2);
    vec2 n = (p_2 / vec2(max(r, 0.001)));
    vec2 _e178 = rot(n, ((t_1 * 0.39) + (0.16 * tide)));
    vec2 k2_ = vec2(((_e178.x * _e178.x) - (_e178.y * _e178.y)), ((2.0 * _e178.x) * _e178.y));
    vec2 k3_ = vec2(dot(k2_, vec2(_e178.x, -(_e178.y))), dot(k2_, _e178.yx));
    vec2 _e205 = rot(n, (0.13 * sin((0.72 * t_1))));
    float left = exp2((-6.4 * (1.0 + _e205.x)));
    float right = exp2((-5.3 * (1.0 - _e205.x)));
    float pinch = (amp * ((hit.x * (left - (0.28 * right))) + (hit.y * (right - (0.28 * left)))));
    float b = ((((((0.984 + ((0.06 + (0.051 * tide)) * k2_.x)) + ((0.051 + (0.027 * motion.z)) * k3_.y)) + ((0.031 * motion.x) * k2_.y)) - ((left + right) * (0.069 + (0.028 * sin((t_1 * 1.7)))))) - (0.103 * pinch)) + ((0.031 * surge) * _e178.y));
    float d = (b - r);
    float _e271 = fwidth(d);
    float px = max(_e271, 0.0001);
    float focus = smoothstep(-0.72, 0.88, ((((0.77 * k2_.y) + (0.38 * k3_.x)) + (0.31 * sin((1.17 * t_1)))) + (0.38 * motion.z)));
    float softness = mix(0.086, 0.022, focus);
    float edge = smoothstep(((-0.95 * softness) - px), ((1.36 * softness) + px), d);
    vec2 far = vec2((0.32 * sin((t_1 * 0.73))), (0.28 * cos((t_1 * 0.61))));
    vec3 shell = mix(middle, mix(warm, cold, smoothstep(-0.83, 0.91, (n.x + (0.21 * sin(t_1))))), 0.68);
    float air = clamp((((0.65 * f_1.z) * amp) + (0.35 * light)), 0.0, 1.0);
    float rays = ((user.x > 0.0) ? clamp(((2.0 * user.x) - 1.0), 0.0, 2.0) : 1.0);
    vec2 norm = (p_2 / vec2(mix(1.0, max(0.71, b), smoothstep(0.36, 1.0, r))));
    vec2 _e378 = curl(norm, (vec2(-0.44, -0.05) + (far * 0.52)), (((1.57 + (0.67 * sin((t_1 * 0.92)))) + (0.55 * tide)) + (0.23 * surge)), 1.58);
    vec2 _e401 = curl(_e378, (vec2(0.48, 0.08) - (far * 0.46)), (((-1.38 + (0.65 * cos((t_1 * 0.71)))) - (0.46 * motion.x)) + (0.31 * motion.z)), 1.88);
    float u = clamp(_e401.x, -1.0, 1.0);
    float s_1 = (0.5 + (0.5 * u));
    vec2 _e410 = pulses(s_1);
    vec2 wave = (_e410 * amp);
    float meeting = (max(0.0, ((wave.x * wave.x) - (wave.y * wave.y))) * 0.25);
    float center_1 = ((1.0 - (u * u)) * (((u * (0.89 + (0.49 * voice))) + (0.24 * sin((t_1 * 1.13)))) + (0.075 * sin(((4.8 * u) - (1.6 * t_1))))));
    float _e452 = sq(u);
    float _e453 = sq(_e452);
    float path = ((_e401.y - center_1) - ((0.106 * wave.y) * (1.0 - _e453)));
    vec2 _e471 = rot(mix(p_2, _e401, 0.39), (((0.82 * sin((slow * 0.83))) + 0.22) + (0.24 * motion.y)));
    float rear = (((((_e471.y + (0.31 * sin(((slow * 0.85) + (3.9 * _e471.x))))) + 0.07) - (0.08 * wave.y)) + (0.13 * tide)) + ((0.07 * surge) * _e471.x));
    float _e500 = sq((r / max(0.75, b)));
    float depth2_ = (1.0 - _e500);
    float z = sqrt((0.5 * (depth2_ + sqrt(((depth2_ * depth2_) + 0.007)))));
    float fall = (0.3 + (0.7 * z));
    float thickness = (0.11 + ((0.075 * (1.0 - detail.x)) * min(1.0, amp)));
    float _e525 = line(path, thickness);
    float caustic = smoothstep(-0.78, 0.85, (sin(((3.8 * u) + (0.64 * t_1))) + (0.44 * _e471.y)));
    float _e542 = fwidth(path);
    float _e546 = line(path, max(mix(0.017, 0.004, caustic), (0.68 * _e542)));
    float _e552 = sq((_e471.x + (0.24 * sin(t_1))));
    float _e557 = fwidth(rear);
    float _e561 = line(rear, max((0.009 + (0.018 * _e552)), (0.74 * _e557)));
    float side = smoothstep(-0.23, 0.81, (((u + (0.26 * cos((t_1 * 0.57)))) + (detail.z * 0.45)) - 0.19));
    vec3 front = mix(warm, cold, side);
    vec3 back = mix(cold, middle, (0.57 + (0.4 * sin(((2.8 * _e471.x) + t_1)))));
    float trans = (0.26 + (0.74 * smoothstep(-0.21, 0.23, path)));
    vec3 diffuse = mix(middle, back, (0.5 + (0.5 * cos(((2.7 * _e471.y) + (t_1 * 1.19))))));
    col = ((middle * (0.04 + (0.17 * z))) + (diffuse * 0.105));
    vec3 _e616 = col;
    float _e621 = line((rear - 0.13), 0.24);
    float _e625 = line(rear, 0.062);
    col = (_e616 + ((back * trans) * (((0.66 * _e621) + (0.46 * _e625)) + ((0.42 + (0.34 * air)) * _e561))));
    vec3 _e637 = col;
    float _e643 = line((path + 0.16), 0.23);
    col = (_e637 + ((mix(middle, front, 0.81) * _e643) * (0.94 + (0.29 * voice))));
    vec3 _e651 = col;
    float _e655 = line((path - 0.15), 0.175);
    col = (_e651 * (1.0 - ((0.74 * _e655) * fall)));
    vec2 _e674 = rot((_e401 + (0.16 * _e471)), ((-0.68 + (0.44 * cos(slow))) + (0.21 * motion.x)));
    float sheet = ((((length(((_e674 + vec2(0.11, ((0.35 * sin((t_1 * 0.7))) + (0.11 * motion.y)))) * vec2(0.85, 1.12))) - 0.78) - (0.081 * motion.x)) + (0.095 * sin((((_e471.x * 5.6) + (_e471.y * 3.1)) + (t_1 * 1.1))))) + (0.076 * path));
    float _e724 = sq(sin((((t_1 * 0.72) + (2.4 * p_2.y)) - 0.61)));
    float reveal = (0.47 + (0.53 * _e724));
    vec3 skim = mix(middle, cold, smoothstep(-0.6, 0.5, (p_2.y + (0.27 * sin(t_1)))));
    vec3 _e738 = col;
    float _e742 = line((sheet - 0.08), 0.12);
    col = (_e738 * (1.0 - ((0.46 * _e742) * reveal)));
    vec3 _e749 = col;
    float _e754 = line((sheet + 0.068), 0.14);
    float _e758 = line(sheet, 0.016);
    float _e762 = fwidth(sheet);
    float _e767 = line(sheet, max(0.002, (_e762 * 0.66)));
    col = (_e749 + ((skim * reveal) * (((0.29 * _e754) + (0.34 * _e758)) + (0.24 * _e767))));
    vec2 _e779 = rot(p_2, ((slow * 0.57) + (0.28 * motion.z)));
    float glass = ((((_e779.y + (0.27 * cos((((_e779.x * 4.2) - (0.86 * slow)) + (0.63 * motion.y))))) + (0.37 * sin((0.69 * slow)))) - (0.19 * motion.x)) + (0.12 * sheet));
    vec3 dye = mix(warm, cold, (0.5 + (0.48 * sin(((2.8 * _e779.x) + slow)))));
    float _e819 = sq(_e779.x);
    float shine = (fall * ((0.46 + (0.43 * _e819)) + (0.29 * air)));
    vec3 _e828 = col;
    float _e831 = line(glass, 0.19);
    float _e837 = line((glass + 0.073), 0.038);
    col = (_e828 + ((dye * shine) * ((0.56 * _e831) + (0.29 * _e837))));
    vec3 _e843 = col;
    float _e847 = line((glass - 0.24), 0.12);
    col = (_e843 * (1.0 - (0.31 * _e847)));
    float _e861 = sq(sin((((3.2 * u) + (0.58 * t_1)) + 0.8)));
    float bright = (0.37 + (0.63 * _e861));
    vec3 pearl = mix(front, vec3(1.0, 0.93, 0.84), (0.34 + min(0.6, meeting)));
    vec3 _e875 = col;
    float _e879 = line(path, 0.042);
    col = (_e875 + (((front * ((0.32 * _e525) + (0.25 * _e879))) * (bright + wave.x)) * fall));
    vec3 _e889 = col;
    float _e893 = line(path, 0.025);
    col = (_e889 + (((pearl * ((_e546 * 0.69) + (0.44 * _e893))) * (((bright + wave.x) + (light * 0.58)) + meeting)) * fall));
    float _e918 = line((_e401.x - 0.1), 0.5);
    float fringe = ((0.015 * sin(((_e401.x * 7.0) + t_1))) + (0.026 * _e918));
    vec3 _e922 = col;
    float _e929 = line(((path + fringe) + 0.035), 0.006);
    col = (_e922 + (((mix(middle, pearl, 0.42) * _e929) * bright) * 0.13));
    float _e942 = sq(((n.x * 0.82) + (n.y * 0.54)));
    float rim = (0.08 + (0.92 * _e942));
    vec3 _e947 = col;
    float _e951 = line((d - 0.11), 0.18);
    float _e954 = line(d, softness);
    float _e965 = line((d - 0.021), max(px, (softness * 0.48)));
    col = (_e947 + ((shell * (((0.69 * _e951) + (0.21 * _e954)) + ((0.27 * focus) * _e965))) * rim));
    vec3 _e971 = col;
    col = (_e971 * depth);
    vec3 _e973 = col;
    vec3 _e974 = col;
    col = (_e973 / (vec3(1.0) + (0.24 * _e974)));
    float cover = (edge * (1.0 - ((border * (0.25 + (0.5 * (1.0 - z)))) * (1.0 - (0.8 * _e525)))));
    float drift = max(0.0, -(d));
    vec2 _e1012 = rot(p_2, (((0.58 * sin((t_1 * 0.63))) + (0.32 * motion.y)) + (0.25 * hit.w)));
    float shore = ((_e1012.y - (0.24 * sin((1.17 * slow)))) + (0.14 * surge));
    float bank = (_e1012.x - (0.29 * cos((0.91 * t_1))));
    float _e1038 = sq((shore / ((0.31 + (0.14 * voice)) + (0.5 * drift))));
    float _e1048 = sq((((_e1012.x - 0.86) + (0.32 * shore)) / 0.48));
    float near = exp2((-(_e1038) - _e1048));
    float _e1062 = sq((((bank + 0.48) + (0.36 * _e1012.y)) / (0.48 + (0.22 * air))));
    float _e1069 = sq(((_e1012.y + 0.8) / 0.44));
    float distant = exp2((-(_e1062) - _e1069));
    float _e1077 = sq(((_e1012.x + 0.84) / 0.41));
    float _e1088 = sq((((_e1012.y - 0.42) + (0.19 * cos(slow))) / 0.28));
    float glint = exp2((-(_e1077) - _e1088));
    float _e1092 = line(path, 0.29);
    float _e1094 = line(d, 0.17);
    float fold = (_e1092 * _e1094);
    float diffuseLight = (0.064 * exp2((-(abs(d)) * 14.0)));
    float _e1115 = sq(sin(slow));
    float spill = (((((0.33 + (0.23 * bass)) * near) + ((0.17 + (0.26 * air)) * distant)) + ((0.1 + (0.24 * _e1115)) * glint)) + (0.21 * fold));
    float room = max(0.001, (1.46 - length(input_.uv)));
    float depthOut = (abs(d) / (((0.107 + (0.091 * near)) + (0.046 * distant)) + (0.027 * air)));
    float _e1157 = sq((drift / room));
    float veil = min(1.0, ((bloom * (diffuseLight + (((0.55 * rays) * spill) * exp2((-(depthOut) * (0.53 + (0.76 * depthOut))))))) * exp2((-0.33 * _e1157))));
    float hazeAlpha = (veil * (1.0 - cover));
    vec3 hazeColor = mix(shell, mix(front, dye, 0.45), (0.34 + (0.39 * fold)));
    float optics = ((detail.y < 0.0) ? clamp((-(detail.y) - 1.0), 0.0, 2.0) : 1.0);
    float spark = clamp((((0.55 * light) + ((0.58 * hit.z) * amp)) + (0.34 * air)), 0.0, 1.0);
    vec2 _e1213 = rot(p_2, ((((0.41 * slow) - (0.2 * t_1)) + (0.35 * sin((t_1 * 0.56)))) + (0.18 * tide)));
    float along = (_e1213.y + (0.16 * sin((slow * 1.27))));
    float lift = ((0.074 + (0.046 * sin((1.45 * slow)))) + (0.049 * spark));
    float arc = (((d + lift) - ((0.66 * along) * along)) + (0.15 * along));
    float _e1241 = sq((along / 0.24));
    float aperture = (exp2(-(_e1241)) * smoothstep(0.44, 0.82, _e1213.x));
    float _e1259 = sq(sin((1.13 * t_1)));
    float film = ((aperture * (0.75 + (0.25 * min(1.0, amp)))) * ((0.07 + (0.34 * _e1259)) + (0.29 * spark)));
    float blur = ((((0.026 + (0.022 * max(0.0, (1.0 - amp)))) + (0.06 * abs(along))) + (0.012 * (1.0 - focus))) + px);
    float _e1286 = line(arc, blur);
    float _e1293 = line((arc + 0.026), (blur * 1.55));
    float ghost = (film * ((0.65 * _e1286) + (0.38 * _e1293)));
    float crossPos = (_e1213.y - (0.36 * cos((slow * 0.74))));
    float tangent = (crossPos + (0.14 * d));
    float _e1310 = sq((tangent / 0.17));
    float _e1316 = sq(((d - 0.029) / 0.041));
    float hot = (exp2((-(_e1310) - _e1316)) * smoothstep(0.38, 0.79, -(_e1213.x)));
    float _e1332 = sq(cos((t_1 * 1.38)));
    float _e1333 = sq(_e1332);
    float flash = (hot * ((0.02 + (0.63 * spark)) + (0.26 * _e1333)));
    float _e1339 = line(path, 0.078);
    float _e1341 = line(sheet, 0.095);
    float knot = (_e1339 * _e1341);
    float _e1353 = line(sheet, 0.008);
    float focusLight = (((0.09 + (0.69 * spark)) * knot) * ((0.54 + (0.67 * _e546)) + (0.53 * _e1353)));
    vec3 _e1358 = col;
    col = (_e1358 + ((mix(front, vec3(1.0), 0.69) * focusLight) * min(1.5, (bloom * optics))));
    vec3 reflection = mix(shell, vec3(1.0), 0.52);
    vec3 fringeColor = mix(cold, warm, smoothstep(-0.032, 0.023, arc));
    float _e1379 = sq((drift / room));
    float mask = ((bloom * optics) * exp2((-0.55 * _e1379)));
    float flare = clamp((mask * (ghost + flash)), 0.0, 1.0);
    vec3 tint = mix(mix(fringeColor, reflection, 0.38), reflection, clamp((hot * 2.0), 0.0, 1.0));
    vec3 _e1397 = col;
    vec3 surface = ((min(_e1397, vec3(1.0)) * cover) + (hazeColor * hazeAlpha));
    float alpha = (cover + hazeAlpha);
    _fs2p_location0 = (vec4((surface + (((vec3(1.0) - surface) * tint) * flare)), (alpha + ((1.0 - alpha) * flare))) * view.w);
    return;
}

