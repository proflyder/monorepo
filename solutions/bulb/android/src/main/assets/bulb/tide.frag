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
    vec2 p_2 = (_e151 / vec2(((1.0 + (0.043 * bass)) + (0.044 * motion.x))));
    float r = length(p_2);
    vec2 n = (p_2 / vec2(max(r, 0.001)));
    vec2 _e172 = rot(n, ((t_1 * 0.39) + (0.16 * tide)));
    vec2 k2_ = vec2(((_e172.x * _e172.x) - (_e172.y * _e172.y)), ((2.0 * _e172.x) * _e172.y));
    vec2 k3_ = vec2(dot(k2_, vec2(_e172.x, -(_e172.y))), dot(k2_, _e172.yx));
    vec2 _e199 = rot(n, (0.13 * sin((0.72 * t_1))));
    float left = exp2((-6.4 * (1.0 + _e199.x)));
    float right = exp2((-5.3 * (1.0 - _e199.x)));
    float pinch = (amp * ((hit.x * (left - (0.28 * right))) + (hit.y * (right - (0.28 * left)))));
    float b = ((((((0.984 + ((0.06 + (0.051 * tide)) * k2_.x)) + ((0.051 + (0.027 * motion.z)) * k3_.y)) + ((0.031 * motion.x) * k2_.y)) - ((left + right) * (0.069 + (0.028 * sin((t_1 * 1.7)))))) - (0.103 * pinch)) + ((0.031 * surge) * _e172.y));
    float d = (b - r);
    float _e265 = fwidth(d);
    float px = max(_e265, 0.0001);
    float focus = smoothstep(-0.72, 0.88, ((((0.77 * k2_.y) + (0.38 * k3_.x)) + (0.31 * sin((1.17 * t_1)))) + (0.38 * motion.z)));
    float softness = mix(0.086, 0.022, focus);
    float edge = smoothstep(((-0.95 * softness) - px), ((1.36 * softness) + px), d);
    vec2 far = vec2((0.32 * sin((t_1 * 0.73))), (0.28 * cos((t_1 * 0.61))));
    vec3 shell = mix(middle, mix(warm, cold, smoothstep(-0.83, 0.91, (n.x + (0.21 * sin(t_1))))), 0.68);
    float air = clamp((((0.65 * f_1.z) * amp) + (0.35 * light)), 0.0, 1.0);
    float rays = ((user.x > 0.0) ? clamp(((2.0 * user.x) - 1.0), 0.0, 2.0) : 1.0);
    vec2 norm = (p_2 / vec2(mix(1.0, max(0.71, b), smoothstep(0.36, 1.0, r))));
    vec2 _e372 = curl(norm, (vec2(-0.44, -0.05) + (far * 0.52)), (((1.57 + (0.67 * sin((t_1 * 0.92)))) + (0.55 * tide)) + (0.23 * surge)), 1.58);
    vec2 _e395 = curl(_e372, (vec2(0.48, 0.08) - (far * 0.46)), (((-1.38 + (0.65 * cos((t_1 * 0.71)))) - (0.46 * motion.x)) + (0.31 * motion.z)), 1.88);
    float u = clamp(_e395.x, -1.0, 1.0);
    float s_1 = (0.5 + (0.5 * u));
    vec2 _e404 = pulses(s_1);
    vec2 wave = (_e404 * amp);
    float meeting = (max(0.0, ((wave.x * wave.x) - (wave.y * wave.y))) * 0.25);
    float center_1 = ((1.0 - (u * u)) * (((u * (0.89 + (0.49 * voice))) + (0.24 * sin((t_1 * 1.13)))) + (0.075 * sin(((4.8 * u) - (1.6 * t_1))))));
    float _e446 = sq(u);
    float _e447 = sq(_e446);
    float path = ((_e395.y - center_1) - ((0.106 * wave.y) * (1.0 - _e447)));
    vec2 _e465 = rot(mix(p_2, _e395, 0.39), (((0.82 * sin((slow * 0.83))) + 0.22) + (0.24 * motion.y)));
    float rear = (((((_e465.y + (0.31 * sin(((slow * 0.85) + (3.9 * _e465.x))))) + 0.07) - (0.08 * wave.y)) + (0.13 * tide)) + ((0.07 * surge) * _e465.x));
    float _e494 = sq((r / max(0.75, b)));
    float depth2_ = (1.0 - _e494);
    float z = sqrt((0.5 * (depth2_ + sqrt(((depth2_ * depth2_) + 0.007)))));
    float fall = (0.3 + (0.7 * z));
    float thickness = (0.11 + ((0.075 * (1.0 - detail.x)) * min(1.0, amp)));
    float _e519 = line(path, thickness);
    float caustic = smoothstep(-0.78, 0.85, (sin(((3.8 * u) + (0.64 * t_1))) + (0.44 * _e465.y)));
    float _e536 = fwidth(path);
    float _e540 = line(path, max(mix(0.017, 0.004, caustic), (0.68 * _e536)));
    float _e546 = sq((_e465.x + (0.24 * sin(t_1))));
    float _e551 = fwidth(rear);
    float _e555 = line(rear, max((0.009 + (0.018 * _e546)), (0.74 * _e551)));
    float side = smoothstep(-0.23, 0.81, (((u + (0.26 * cos((t_1 * 0.57)))) + (detail.z * 0.45)) - 0.19));
    vec3 front = mix(warm, cold, side);
    vec3 back = mix(cold, middle, (0.57 + (0.4 * sin(((2.8 * _e465.x) + t_1)))));
    float trans = (0.26 + (0.74 * smoothstep(-0.21, 0.23, path)));
    vec3 diffuse = mix(middle, back, (0.5 + (0.5 * cos(((2.7 * _e465.y) + (t_1 * 1.19))))));
    col = ((middle * (0.04 + (0.17 * z))) + (diffuse * 0.105));
    vec3 _e610 = col;
    float _e615 = line((rear - 0.13), 0.24);
    float _e619 = line(rear, 0.062);
    col = (_e610 + ((back * trans) * (((0.66 * _e615) + (0.46 * _e619)) + ((0.42 + (0.34 * air)) * _e555))));
    vec3 _e631 = col;
    float _e637 = line((path + 0.16), 0.23);
    col = (_e631 + ((mix(middle, front, 0.81) * _e637) * (0.94 + (0.29 * voice))));
    vec3 _e645 = col;
    float _e649 = line((path - 0.15), 0.175);
    col = (_e645 * (1.0 - ((0.74 * _e649) * fall)));
    vec2 _e668 = rot((_e395 + (0.16 * _e465)), ((-0.68 + (0.44 * cos(slow))) + (0.21 * motion.x)));
    float sheet = ((((length(((_e668 + vec2(0.11, ((0.35 * sin((t_1 * 0.7))) + (0.11 * motion.y)))) * vec2(0.85, 1.12))) - 0.78) - (0.081 * motion.x)) + (0.095 * sin((((_e465.x * 5.6) + (_e465.y * 3.1)) + (t_1 * 1.1))))) + (0.076 * path));
    float _e718 = sq(sin((((t_1 * 0.72) + (2.4 * p_2.y)) - 0.61)));
    float reveal = (0.47 + (0.53 * _e718));
    vec3 skim = mix(middle, cold, smoothstep(-0.6, 0.5, (p_2.y + (0.27 * sin(t_1)))));
    vec3 _e732 = col;
    float _e736 = line((sheet - 0.08), 0.12);
    col = (_e732 * (1.0 - ((0.46 * _e736) * reveal)));
    vec3 _e743 = col;
    float _e748 = line((sheet + 0.068), 0.14);
    float _e752 = line(sheet, 0.016);
    float _e756 = fwidth(sheet);
    float _e761 = line(sheet, max(0.002, (_e756 * 0.66)));
    col = (_e743 + ((skim * reveal) * (((0.29 * _e748) + (0.34 * _e752)) + (0.24 * _e761))));
    vec2 _e773 = rot(p_2, ((slow * 0.57) + (0.28 * motion.z)));
    float glass = ((((_e773.y + (0.27 * cos((((_e773.x * 4.2) - (0.86 * slow)) + (0.63 * motion.y))))) + (0.37 * sin((0.69 * slow)))) - (0.19 * motion.x)) + (0.12 * sheet));
    vec3 dye = mix(warm, cold, (0.5 + (0.48 * sin(((2.8 * _e773.x) + slow)))));
    float _e813 = sq(_e773.x);
    float shine = (fall * ((0.46 + (0.43 * _e813)) + (0.29 * air)));
    vec3 _e822 = col;
    float _e825 = line(glass, 0.19);
    float _e831 = line((glass + 0.073), 0.038);
    col = (_e822 + ((dye * shine) * ((0.56 * _e825) + (0.29 * _e831))));
    vec3 _e837 = col;
    float _e841 = line((glass - 0.24), 0.12);
    col = (_e837 * (1.0 - (0.31 * _e841)));
    float _e855 = sq(sin((((3.2 * u) + (0.58 * t_1)) + 0.8)));
    float bright = (0.37 + (0.63 * _e855));
    vec3 pearl = mix(front, vec3(1.0, 0.93, 0.84), (0.34 + min(0.6, meeting)));
    vec3 _e869 = col;
    float _e873 = line(path, 0.042);
    col = (_e869 + (((front * ((0.32 * _e519) + (0.25 * _e873))) * (bright + wave.x)) * fall));
    vec3 _e883 = col;
    float _e887 = line(path, 0.025);
    col = (_e883 + (((pearl * ((_e540 * 0.69) + (0.44 * _e887))) * (((bright + wave.x) + (light * 0.58)) + meeting)) * fall));
    float _e912 = line((_e395.x - 0.1), 0.5);
    float fringe = ((0.015 * sin(((_e395.x * 7.0) + t_1))) + (0.026 * _e912));
    vec3 _e916 = col;
    float _e923 = line(((path + fringe) + 0.035), 0.006);
    col = (_e916 + (((mix(middle, pearl, 0.42) * _e923) * bright) * 0.13));
    float _e936 = sq(((n.x * 0.82) + (n.y * 0.54)));
    float rim = (0.08 + (0.92 * _e936));
    vec3 _e941 = col;
    float _e945 = line((d - 0.11), 0.18);
    float _e948 = line(d, softness);
    float _e959 = line((d - 0.021), max(px, (softness * 0.48)));
    col = (_e941 + ((shell * (((0.69 * _e945) + (0.21 * _e948)) + ((0.27 * focus) * _e959))) * rim));
    vec3 _e965 = col;
    col = (_e965 * depth);
    vec3 _e967 = col;
    vec3 _e968 = col;
    col = (_e967 / (vec3(1.0) + (0.24 * _e968)));
    float cover = (edge * (1.0 - ((border * (0.25 + (0.5 * (1.0 - z)))) * (1.0 - (0.8 * _e519)))));
    float drift = max(0.0, -(d));
    vec2 _e1006 = rot(p_2, (((0.58 * sin((t_1 * 0.63))) + (0.32 * motion.y)) + (0.25 * hit.w)));
    float shore = ((_e1006.y - (0.24 * sin((1.17 * slow)))) + (0.14 * surge));
    float bank = (_e1006.x - (0.29 * cos((0.91 * t_1))));
    float _e1032 = sq((shore / ((0.31 + (0.14 * voice)) + (0.5 * drift))));
    float _e1042 = sq((((_e1006.x - 0.86) + (0.32 * shore)) / 0.48));
    float near = exp2((-(_e1032) - _e1042));
    float _e1056 = sq((((bank + 0.48) + (0.36 * _e1006.y)) / (0.48 + (0.22 * air))));
    float _e1063 = sq(((_e1006.y + 0.8) / 0.44));
    float distant = exp2((-(_e1056) - _e1063));
    float _e1071 = sq(((_e1006.x + 0.84) / 0.41));
    float _e1082 = sq((((_e1006.y - 0.42) + (0.19 * cos(slow))) / 0.28));
    float glint = exp2((-(_e1071) - _e1082));
    float _e1086 = line(path, 0.29);
    float _e1088 = line(d, 0.17);
    float fold = (_e1086 * _e1088);
    float diffuseLight = (0.064 * exp2((-(abs(d)) * 14.0)));
    float _e1109 = sq(sin(slow));
    float spill = (((((0.33 + (0.23 * bass)) * near) + ((0.17 + (0.26 * air)) * distant)) + ((0.1 + (0.24 * _e1109)) * glint)) + (0.21 * fold));
    float room = max(0.001, (1.46 - length(input_.uv)));
    float depthOut = (abs(d) / (((0.107 + (0.091 * near)) + (0.046 * distant)) + (0.027 * air)));
    float _e1151 = sq((drift / room));
    float veil = min(1.0, ((bloom * (diffuseLight + (((0.55 * rays) * spill) * exp2((-(depthOut) * (0.53 + (0.76 * depthOut))))))) * exp2((-0.33 * _e1151))));
    float hazeAlpha = (veil * (1.0 - cover));
    vec3 hazeColor = mix(shell, mix(front, dye, 0.45), (0.34 + (0.39 * fold)));
    float optics = ((detail.y < 0.0) ? clamp((-(detail.y) - 1.0), 0.0, 2.0) : 1.0);
    float spark = clamp((((0.55 * light) + ((0.58 * hit.z) * amp)) + (0.34 * air)), 0.0, 1.0);
    vec2 _e1207 = rot(p_2, ((((0.41 * slow) - (0.2 * t_1)) + (0.35 * sin((t_1 * 0.56)))) + (0.18 * tide)));
    float along = (_e1207.y + (0.16 * sin((slow * 1.27))));
    float lift = ((0.074 + (0.046 * sin((1.45 * slow)))) + (0.049 * spark));
    float arc = (((d + lift) - ((0.66 * along) * along)) + (0.15 * along));
    float _e1235 = sq((along / 0.24));
    float aperture = (exp2(-(_e1235)) * smoothstep(0.44, 0.82, _e1207.x));
    float _e1253 = sq(sin((1.13 * t_1)));
    float film = ((aperture * (0.75 + (0.25 * min(1.0, amp)))) * ((0.07 + (0.34 * _e1253)) + (0.29 * spark)));
    float blur = ((((0.026 + (0.022 * max(0.0, (1.0 - amp)))) + (0.06 * abs(along))) + (0.012 * (1.0 - focus))) + px);
    float _e1280 = line(arc, blur);
    float _e1287 = line((arc + 0.026), (blur * 1.55));
    float ghost = (film * ((0.65 * _e1280) + (0.38 * _e1287)));
    float crossPos = (_e1207.y - (0.36 * cos((slow * 0.74))));
    float tangent = (crossPos + (0.14 * d));
    float _e1304 = sq((tangent / 0.17));
    float _e1310 = sq(((d - 0.029) / 0.041));
    float hot = (exp2((-(_e1304) - _e1310)) * smoothstep(0.38, 0.79, -(_e1207.x)));
    float _e1326 = sq(cos((t_1 * 1.38)));
    float _e1327 = sq(_e1326);
    float flash = (hot * ((0.02 + (0.63 * spark)) + (0.26 * _e1327)));
    float _e1333 = line(path, 0.078);
    float _e1335 = line(sheet, 0.095);
    float knot = (_e1333 * _e1335);
    float _e1347 = line(sheet, 0.008);
    float focusLight = (((0.09 + (0.69 * spark)) * knot) * ((0.54 + (0.67 * _e540)) + (0.53 * _e1347)));
    vec3 _e1352 = col;
    col = (_e1352 + ((mix(front, vec3(1.0), 0.69) * focusLight) * min(1.5, (bloom * optics))));
    vec3 reflection = mix(shell, vec3(1.0), 0.52);
    vec3 fringeColor = mix(cold, warm, smoothstep(-0.032, 0.023, arc));
    float _e1373 = sq((drift / room));
    float mask = ((bloom * optics) * exp2((-0.55 * _e1373)));
    float flare = clamp((mask * (ghost + flash)), 0.0, 1.0);
    vec3 tint = mix(mix(fringeColor, reflection, 0.38), reflection, clamp((hot * 2.0), 0.0, 1.0));
    vec3 _e1391 = col;
    vec3 surface = ((min(_e1391, vec3(1.0)) * cover) + (hazeColor * hazeAlpha));
    float alpha = (cover + hazeAlpha);
    _fs2p_location0 = (vec4((surface + (((vec3(1.0) - surface) * tint) * flare)), (alpha + ((1.0 - alpha) * flare))) * view.w);
    return;
}

