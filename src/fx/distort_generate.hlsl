// @name Lens Distortion
// @kind effect
// @category Distort
// @param curv "Curvature" float -100 100 0
// @param vdec "Vertical Decentering" float -100 100 0
// @param hdec "Horizontal Decentering" float -100 100 0
// @param vprism "Vertical Prism FX" float -100 100 0
// @param hprism "Horizontal Prism FX" float -100 100 0
// @param fill "Fill Alpha" bool 1
float4 effect(float2 uv) {
    float2 c = float2(0.5 + hdec / 400.0, 0.5 + vdec / 400.0);
    float2 d = uv - c;
    float r2 = dot(k_asp(d), k_asp(d));
    float k = -curv / 100.0;
    float2 p = c + d * (1.0 + k * r2) / (1.0 + max(k, 0.0) * 0.5);
    p += float2(hprism, vprism) / 400.0 * r2;
    if (!inside(p)) return fill > 0.5 ? float4(0, 0, 0, 0) : A(clamp(p, 0, 1));
    return A(p);
}
//@@@@
// @name Magnify
// @kind effect
// @category Distort
// @param shape "Shape" choice 0 Circle|Square
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param mag "Magnification" float 100 600 200
// @param size "Size (%)" float 1 100 20
// @param feather "Feather (%)" float 0 50 5
// @param op "Opacity" float 0 100 100
float4 effect(float2 uv) {
    float2 c = float2(cx, cy) / 100.0;
    float2 d = k_asp(uv) - k_asp(c);
    float dist = shape < 0.5 ? length(d) : max(abs(d.x), abs(d.y));
    float r = size / 100.0;
    float m = 1.0 - smoothstep(r - feather / 100.0, r, dist);
    float2 src = c + (uv - c) * 100.0 / mag;
    return lerp(A(uv), A(src), m * op / 100.0);
}
//@@@@
// @name Offset
// @kind effect
// @category Distort
// @param sx "Shift Center X (%)" float -100 100 25
// @param sy "Shift Center Y (%)" float -100 100 0
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float2 p = frac(uv - float2(sx, sy) / 100.0 + 1.0);
    return lerp(A(p), A(uv), blend / 100.0);
}
//@@@@
// @name Spherize
// @kind effect
// @category Distort
// @param radius "Radius (%)" float 0 100 30
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param amount "Amount" float -100 100 100
float4 effect(float2 uv) {
    float2 c = float2(cx, cy) / 100.0;
    float2 d = k_asp(uv) - k_asp(c);
    float r = radius / 100.0;
    float l = length(d);
    if (l >= r || r <= 0.0) return A(uv);
    float t = l / r;
    float k = amount / 100.0;
    float nt = k >= 0 ? lerp(t, asin(t) / 1.5708 * t, k) : lerp(t, sin(t * 1.5708), -k);
    float2 nd = d * (nt / max(t, 1e-5));
    return A(c + float2(nd.x * SIZE.y / SIZE.x, nd.y));
}
//@@@@
// @name Transform
// @kind effect
// @category Distort
// @param ax "Anchor X (%)" float -100 200 50
// @param ay "Anchor Y (%)" float -100 200 50
// @param px "Position X (%)" float -100 200 50
// @param py "Position Y (%)" float -100 200 50
// @param sh "Scale Height" float 0 600 100
// @param sw "Scale Width" float 0 600 100
// @param skew "Skew" float -70 70 0
// @param skax "Skew Axis" float -180 180 0
// @param rot "Rotation" float -360 360 0
// @param op "Opacity" float 0 100 100
float4 effect(float2 uv) {
    // Inverse of: anchor -> scale -> skew -> rotate -> position (in frame-height units).
    float2 p = k_asp(uv) - k_asp(float2(px, py) / 100.0);
    p = k_rot(p, -rot);
    p = k_rot(p, -skax);
    p.x -= p.y * tan(radians(skew));
    p = k_rot(p, skax);
    p /= max(float2(sw, sh) / 100.0, 1e-4);
    p += k_asp(float2(ax, ay) / 100.0);
    float2 src = float2(p.x * SIZE.y / SIZE.x, p.y);
    return Ab(src) * op / 100.0;
}
//@@@@
// @name Twirl
// @kind effect
// @category Distort
// @param angle "Angle" float -1080 1080 90
// @param radius "Twirl Radius (%)" float 0 100 40
// @param cx "Twirl Center X (%)" float 0 100 50
// @param cy "Twirl Center Y (%)" float 0 100 50
float4 effect(float2 uv) {
    float2 c = k_asp(float2(cx, cy) / 100.0);
    float2 d = k_asp(uv) - c;
    float r = radius / 100.0;
    float l = length(d);
    if (l >= r || r <= 0) return A(uv);
    float t = 1.0 - l / r;
    float2 nd = k_rot(d, angle * t * t);
    float2 p = c + nd;
    return A(float2(p.x * SIZE.y / SIZE.x, p.y));
}
//@@@@
// @name Wave Warp
// @kind effect
// @category Distort
// @param wtype "Wave Type" choice 0 Sine|Square|Triangle|Sawtooth|Circle|Semicircle|Uncircle|Noise|Smooth Noise
// @param height "Wave Height" float 0 200 10
// @param width "Wave Width" float 1 1000 40
// @param direction "Direction" float -180 180 90
// @param speed "Wave Speed" float -10 10 1
// @param phase "Phase" float -360 360 0
float4 effect(float2 uv) {
    float2 dir = float2(sin(radians(direction)), -cos(radians(direction)));
    float2 perp = float2(-dir.y, dir.x);
    float2 pp = uv * SIZE / REF;
    float x = dot(pp, dir) / width + TIME * speed + phase / 360.0;
    float f = frac(x);
    int t = (int)(wtype + 0.5);
    float w;
    if (t == 0) w = sin(x * 6.2832);
    else if (t == 1) w = f < 0.5 ? 1 : -1;
    else if (t == 2) w = 1 - 4 * abs(f - 0.5);
    else if (t == 3) w = f * 2 - 1;
    else if (t == 4) w = sqrt(saturate(1 - (f * 2 - 1) * (f * 2 - 1))) * (frac(x * 0.5) < 0.5 ? 1 : -1);
    else if (t == 5) w = sqrt(saturate(1 - (f * 2 - 1) * (f * 2 - 1)));
    else if (t == 6) w = 1 - sqrt(saturate(1 - (f * 2 - 1) * (f * 2 - 1)));
    else if (t == 7) w = k_hash(float2(floor(x * 8), 3.1)) * 2 - 1;
    else w = k_noise(float2(x * 4, 1.7)) * 2 - 1;
    float2 off = perp * w * height * REF * PX;
    return A(uv + off);
}
//@@@@
// @name Turbulent Displace
// @kind effect
// @category Distort
// @param dtype "Displacement" choice 0 Turbulent|Bulge|Twist|Horizontal Displacement|Vertical Displacement
// @param amount "Amount" float 0 300 50
// @param size "Size" float 2 200 60
// @param ox "Offset X" float -1000 1000 0
// @param oy "Offset Y" float -1000 1000 0
// @param cplx "Complexity" float 1 8 2
// @param evo "Evolution" float -3600 3600 0
float4 effect(float2 uv) {
    float2 p = (uv * SIZE / REF + float2(ox, oy)) / size;
    float e = evo / 360.0;
    float nx = k_fbm(p + float2(e, 0), cplx) - 0.5;
    float ny = k_fbm(p + float2(5.2, 1.3 + e), cplx) - 0.5;
    float2 d;
    int t = (int)(dtype + 0.5);
    if (t == 0) d = float2(nx, ny);
    else if (t == 1) { float2 c = uv - 0.5; d = c * nx * 2.0; }
    else if (t == 2) { float2 c = uv - 0.5; d = float2(-c.y, c.x) * nx * 2.0; }
    else if (t == 3) d = float2(nx, 0);
    else d = float2(0, ny);
    return A(uv + d * amount * REF * PX * 2.0);
}
//@@@@
// @name Corner Pin
// @kind effect
// @category Distort
// @param ulx "Upper Left X (%)" float -100 200 0
// @param uly "Upper Left Y (%)" float -100 200 0
// @param urx "Upper Right X (%)" float -100 200 100
// @param ury "Upper Right Y (%)" float -100 200 0
// @param llx "Lower Left X (%)" float -100 200 0
// @param lly "Lower Left Y (%)" float -100 200 100
// @param lrx "Lower Right X (%)" float -100 200 100
// @param lry "Lower Right Y (%)" float -100 200 100
float4 effect(float2 uv) {
    // Inverse bilinear mapping: which point of the picture lands here.
    float2 a = float2(ulx, uly) / 100.0, b = float2(urx, ury) / 100.0, c = float2(lrx, lry) / 100.0, d = float2(llx, lly) / 100.0;
    float2 e = b - a, f = d - a, g = a - b + c - d, h = uv - a;
    float k2 = e.x * g.y - e.y * g.x;
    float k1 = e.x * f.y - e.y * f.x + h.x * g.y - h.y * g.x;
    float k0 = h.x * f.y - h.y * f.x;
    float v;
    if (abs(k2) < 1e-6) v = -k0 / k1;
    else {
        float w = k1 * k1 - 4.0 * k0 * k2;
        if (w < 0.0) return 0;
        w = sqrt(w);
        v = (-k1 - w) / (2.0 * k2);
        if (v < 0.0 || v > 1.0) v = (-k1 + w) / (2.0 * k2);
    }
    float den = e.x + g.x * v;
    float u = abs(den) > 1e-6 ? (h.x - f.x * v) / den : (h.y - f.y * v) / (e.y + g.y * v);
    return Ab(float2(u, v));
}
//@@@@
// @name Bend
// @kind effect
// @category Distort
// @param hint "Horizontal Intensity" float 0 100 20
// @param hrate "Horizontal Rate" float 0 10 1
// @param hwidth "Horizontal Width" float 1 100 30
// @param vint "Vertical Intensity" float 0 100 0
// @param vrate "Vertical Rate" float 0 10 1
// @param vwidth "Vertical Width" float 1 100 30
float4 effect(float2 uv) {
    float dx = sin((uv.y * 100.0 / hwidth) * 6.2832 + TIME * hrate * 6.2832) * hint / 2000.0;
    float dy = sin((uv.x * 100.0 / vwidth) * 6.2832 + TIME * vrate * 6.2832) * vint / 2000.0;
    return A(uv + float2(dx, dy));
}
//@@@@
// @name 4-Color Gradient
// @kind effect
// @category Generate
// @param p1x "Point 1 X (%)" float 0 100 10
// @param p1y "Point 1 Y (%)" float 0 100 10
// @param c1 "Color 1" color #FFFF00
// @param p2x "Point 2 X (%)" float 0 100 90
// @param p2y "Point 2 Y (%)" float 0 100 10
// @param c2 "Color 2" color #00FF00
// @param p3x "Point 3 X (%)" float 0 100 10
// @param p3y "Point 3 Y (%)" float 0 100 90
// @param c3 "Color 3" color #FF00FF
// @param p4x "Point 4 X (%)" float 0 100 90
// @param p4y "Point 4 Y (%)" float 0 100 90
// @param c4 "Color 4" color #0000FF
// @param blend "Blend" float 1 400 100
// @param op "Opacity" float 0 100 100
// @param mode "Blending Mode" choice 0 Normal|Add|Multiply|Screen|Overlay|Darken|Lighten|Difference
float4 effect(float2 uv) {
    float2 q = k_asp(uv);
    float p = 1.0 + blend / 50.0;
    float w1 = 1.0 / pow(max(distance(q, k_asp(float2(p1x, p1y) / 100)), 1e-3), p);
    float w2 = 1.0 / pow(max(distance(q, k_asp(float2(p2x, p2y) / 100)), 1e-3), p);
    float w3 = 1.0 / pow(max(distance(q, k_asp(float2(p3x, p3y) / 100)), 1e-3), p);
    float w4 = 1.0 / pow(max(distance(q, k_asp(float2(p4x, p4y) / 100)), 1e-3), p);
    float3 col = (k_col(c1) * w1 + k_col(c2) * w2 + k_col(c3) * w3 + k_col(c4) * w4) / (w1 + w2 + w3 + w4);
    return k_blend(A(uv), col, op / 100.0, mode);
}
//@@@@
// @name Cell Pattern
// @kind effect
// @category Generate
// @param pat "Cell Pattern" choice 0 Bubbles|Crystals|Plates|Pillow
// @param inv "Invert" bool 0
// @param contr "Contrast" float 0 400 100
// @param size "Size" float 5 400 60
// @param ox "Offset X" float -1000 1000 0
// @param oy "Offset Y" float -1000 1000 0
// @param evo "Evolution" float -3600 3600 0
// @param op "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float2 p = (uv * SIZE / REF + float2(ox, oy)) / size;
    float2 i = floor(p);
    float d1 = 9, d2 = 9; float id = 0;
    [unroll] for (int y = -1; y <= 1; y++) [unroll] for (int x = -1; x <= 1; x++) {
        float2 g = i + float2(x, y);
        float2 o = 0.5 + 0.45 * sin(evo / 57.3 + 6.2832 * k_hash2(g));
        float d = length(g + o - p);
        if (d < d1) { d2 = d1; d1 = d; id = k_hash(g); } else if (d < d2) d2 = d;
    }
    float v;
    int t = (int)(pat + 0.5);
    if (t == 0) v = 1 - d1;
    else if (t == 1) v = id;
    else if (t == 2) v = saturate((d2 - d1) * 4);
    else v = saturate(1 - d1 * d1 * 1.5);
    v = saturate((v - 0.5) * contr / 100.0 + 0.5);
    if (inv > 0.5) v = 1 - v;
    return lerp(float4(v, v, v, 1), A(uv), op / 100.0);
}
//@@@@
// @name Checkerboard
// @kind effect
// @category Generate
// @param ax "Anchor X (%)" float 0 100 0
// @param ay "Anchor Y (%)" float 0 100 0
// @param size "Size" float 2 500 64
// @param col "Color" color #FFFFFF
// @param op "Opacity" float 0 100 100
// @param mode "Blending Mode" choice 0 None|Normal|Add|Multiply|Screen
float4 effect(float2 uv) {
    float2 p = (uv - float2(ax, ay) / 100.0) * SIZE / (size * REF);
    float on = fmod(floor(p.x) + floor(p.y) + 1000.0, 2.0) < 0.5 ? 1.0 : 0.0;
    float m = mode;
    if (m < 0.5) return float4(k_col(col), 1) * on * op / 100.0;
    float km = m < 1.5 ? 0 : m < 2.5 ? 1 : m < 3.5 ? 2 : 3;
    return on > 0.5 ? k_blend(A(uv), k_col(col), op / 100.0, km) : A(uv);
}
//@@@@
// @name Circle
// @kind effect
// @category Generate
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param radius "Radius (%)" float 0 100 20
// @param edge "Edge" choice 0 None|Thickness|Feather Outer Edge
// @param thick "Thickness (%)" float 0 50 2
// @param feather "Feather (%)" float 0 50 0
// @param inv "Invert Circle" bool 0
// @param col "Color" color #FFFFFF
// @param op "Opacity" float 0 100 100
// @param mode "Blending Mode" choice 0 Normal|Add|Multiply|Screen|Overlay|Darken|Lighten|Difference
float4 effect(float2 uv) {
    float d = length(k_asp(uv) - k_asp(float2(cx, cy) / 100.0));
    float r = radius / 100.0;
    float aa = PX.y;
    float m;
    if (edge > 0.5 && edge < 1.5) m = saturate((thick / 100.0 - abs(d - r)) / aa + 0.5);
    else if (edge > 1.5) m = 1.0 - smoothstep(r, r + feather / 100.0 + aa, d);
    else m = saturate((r - d) / aa + 0.5);
    if (inv > 0.5) m = 1 - m;
    return lerp(A(uv), k_blend(A(uv), k_col(col), op / 100.0, mode), m);
}
//@@@@
// @name Ellipse
// @kind effect
// @category Generate
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param ew "Width (%)" float 1 200 40
// @param eh "Height (%)" float 1 200 30
// @param thick "Thickness (%)" float 0 50 2
// @param soft "Softness (%)" float 0 50 1
// @param inc "Inside Color" color #FFFFFF
// @param outc "Outside Color" color #FF6020
// @param comp "Composite On Original" bool 0
float4 effect(float2 uv) {
    float2 d = (uv - float2(cx, cy) / 100.0) / (float2(ew, eh) / 200.0);
    float r = length(d);
    float t = thick / 100.0 / (min(ew, eh) / 200.0);
    float s = soft / 100.0 / (min(ew, eh) / 200.0) + 1e-3;
    float ring = saturate(1.0 - abs(r - 1.0) / (t * 0.5 + s));
    float3 col = lerp(k_col(outc), k_col(inc), saturate(1 - abs(r - 1) / max(t * 0.5, 1e-3)));
    float4 o = float4(col, 1) * ring;
    if (comp > 0.5) return o + A(uv) * (1 - o.a);
    return o;
}
//@@@@
// @name Grid
// @kind effect
// @category Generate
// @param ax "Anchor X (%)" float 0 100 0
// @param ay "Anchor Y (%)" float 0 100 0
// @param size "Size" float 4 500 80
// @param border "Border" float 0 50 2
// @param feather "Feather" float 0 20 0
// @param inv "Invert Grid" bool 0
// @param col "Color" color #FFFFFF
// @param op "Opacity" float 0 100 100
// @param mode "Blending Mode" choice 0 Normal|Add|Multiply|Screen|Overlay|Darken|Lighten|Difference
float4 effect(float2 uv) {
    float2 p = (uv - float2(ax, ay) / 100.0) * SIZE / REF;
    float2 f = abs(frac(p / size + 0.5) - 0.5) * size;
    float d = min(f.x, f.y);
    float m = 1.0 - smoothstep(border * 0.5, border * 0.5 + feather + 1.0, d);
    if (inv > 0.5) m = 1 - m;
    return lerp(A(uv), k_blend(A(uv), k_col(col), op / 100.0, mode), m);
}
//@@@@
// @name Lens Flare
// @kind effect
// @category Generate
// @param cx "Flare Center X (%)" float -50 150 30
// @param cy "Flare Center Y (%)" float -50 150 30
// @param bright "Flare Brightness" float 0 300 100
// @param lens "Lens Type" choice 0 50-300mm Zoom|35mm Prime|105mm Prime
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float2 c = k_asp(float2(cx, cy) / 100.0);
    float2 q = k_asp(uv);
    float2 mid = k_asp(float2(0.5, 0.5));
    float b = bright / 100.0;
    float d = length(q - c);
    float3 l = float3(1.0, 0.9, 0.7) * pow(saturate(1 - d * 1.6), 6.0) * 1.6;
    l += float3(1, 0.95, 0.85) * 0.02 / (d + 0.02);
    // Streak and ghosts along the line through the centre of the frame.
    l += float3(0.6, 0.7, 1.0) * pow(saturate(1 - abs(q.y - c.y) * 30), 4) * saturate(1 - abs(q.x - c.x) * 1.2) * 0.4;
    float2 axis = mid - c;
    float n = lens < 0.5 ? 5 : lens < 1.5 ? 3 : 4;
    [loop] for (float i = 1; i <= n; i += 1) {
        float2 g = c + axis * (i * 0.45);
        float rr = 0.02 + 0.03 * frac(i * 0.37);
        float gd = length(q - g);
        float3 gc = k_hsv2rgb(float3(frac(i * 0.21 + 0.55), 0.6, 1));
        l += gc * (1 - smoothstep(rr * 0.6, rr, gd)) * 0.25;
    }
    float4 base = A(uv);
    float3 o = 1 - (1 - k_un(base).rgb) * (1 - saturate(l * b));
    float4 r = float4(o, 1) * max(base.a, saturate(k_luma(l * b)));
    r = float4(o * max(base.a, 1e-5), base.a);
    return lerp(r, base, blend / 100.0);
}
//@@@@
// @name Lightning
// @kind effect
// @category Generate
// @param sx "Start X (%)" float 0 100 20
// @param sy "Start Y (%)" float 0 100 10
// @param ex "End X (%)" float 0 100 80
// @param ey "End Y (%)" float 0 100 90
// @param segs "Segments" float 1 32 8
// @param ampl "Amplitude" float 0 100 10
// @param width "Width" float 1 60 6
// @param core "Core Width" float 0 1 0.4
// @param outc "Outside Color" color #3060FF
// @param inc "Inside Color" color #FFFFFF
// @param speed "Speed" float 0 30 10
float4 effect(float2 uv) {
    float2 a = k_asp(float2(sx, sy) / 100.0), b = k_asp(float2(ex, ey) / 100.0);
    float2 q = k_asp(uv);
    float2 ab = b - a;
    float len = max(length(ab), 1e-4);
    float t = saturate(dot(q - a, ab) / (len * len));
    float2 n = float2(-ab.y, ab.x) / len;
    float tm = floor(TIME * speed);
    // A jagged path: noise across the bolt, finer detail on top.
    float off = (k_noise(float2(t * segs, tm)) - 0.5) * 2.0 + (k_noise(float2(t * segs * 4.0, tm + 7.0)) - 0.5) * 0.5;
    off *= ampl / 100.0 * len * 0.5 * sin(t * 3.1416);
    float d = abs(dot(q - a, n) - off) * SIZE.y / REF;
    if (t <= 0.0 || t >= 1.0) d = 1e5;
    float glow = exp(-d / width);
    float inner = saturate(1.0 - d / max(width * core, 0.5));
    float3 col = k_col(outc) * glow + k_col(inc) * inner;
    float4 base = A(uv);
    float3 o = 1 - (1 - k_un(base).rgb) * (1 - saturate(col));
    float oa = max(base.a, saturate(glow + inner));
    return float4(o * oa, oa);
}
//@@@@
// @name Ramp
// @kind effect
// @category Generate
// @param sx "Start of Ramp X (%)" float -50 150 50
// @param sy "Start of Ramp Y (%)" float -50 150 0
// @param sc "Start Color" color #000000
// @param ex "End of Ramp X (%)" float -50 150 50
// @param ey "End of Ramp Y (%)" float -50 150 100
// @param ec "End Color" color #FFFFFF
// @param shape "Ramp Shape" choice 0 Linear Ramp|Radial Ramp
// @param scatter "Ramp Scatter" float 0 100 0
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float2 a = k_asp(float2(sx, sy) / 100.0), b = k_asp(float2(ex, ey) / 100.0);
    float2 q = k_asp(uv);
    float t = shape < 0.5 ? dot(q - a, b - a) / max(dot(b - a, b - a), 1e-6) : length(q - a) / max(length(b - a), 1e-4);
    t = saturate(t + (k_hash(uv * SIZE) - 0.5) * scatter / 400.0);
    float3 col = lerp(k_col(sc), k_col(ec), t);
    return lerp(float4(col, 1), A(uv), blend / 100.0);
}
