// @name Radial Blur
// @kind effect
// @category Blur & Sharpen
// @param rtype "Type" choice 0 Spin|Zoom
// @param amount "Amount" float 0 100 10
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
float4 effect(float2 uv) {
    float2 c = float2(cx, cy) / 100.0;
    float4 acc = 0;
    const float n = 48.0;
    [loop] for (float i = 0; i < n; i += 1) {
        float k = (i / (n - 1) - 0.5) * amount / 100.0;
        float2 p;
        if (rtype < 0.5) {
            float2 d = k_asp(uv) - k_asp(c);
            float2 r = k_rot(d, k * 60.0);
            p = k_asp(c) + r;
            p.x = p.x * SIZE.y / SIZE.x;
        } else {
            p = c + (uv - c) * (1.0 - k * 0.6);
        }
        acc += A(p);
    }
    return acc / n;
}
//@@@@
// @name Box Blur
// @kind effect
// @category Blur & Sharpen
// @param radius "Blur Radius" float 0 100 8
// @param iters "Iterations" float 1 3 1
// @param dims "Blur Dimensions" choice 0 Horizontal and Vertical|Horizontal|Vertical
// @passes 6
// @downscale radius 8
float4 effect(float2 uv) {
    // Passes alternate horizontal / vertical; extra iterations make it smoother.
    float it = floor(PASS / 2.0);
    if (it >= round(iters)) return A(uv);
    bool horiz = fmod(PASS, 2.0) < 0.5;
    if ((horiz && dims > 1.5) || (!horiz && dims > 0.5 && dims < 1.5)) return A(uv);
    float r = radius * REF;
    if (r < 0.5) return A(uv);
    float2 dir = horiz ? float2(PX.x, 0) : float2(0, PX.y);
    float steps = min(ceil(r), 40.0);
    float4 acc = 0;
    [loop] for (float i = -steps; i <= steps; i += 1.0) acc += A(uv + dir * (i * r / steps));
    return acc / (2.0 * steps + 1.0);
}
//@@@@
// @name Bilateral Blur
// @kind effect
// @category Blur & Sharpen
// @param radius "Radius" float 0 30 6
// @param thresh "Threshold" float 1 100 20
float4 effect(float2 uv) {
    // Smooths flat areas but keeps edges: neighbours far in colour count less.
    float4 c = A(uv);
    float r = radius * REF;
    if (r < 0.5) return c;
    float t = thresh / 100.0;
    float4 acc = c; float ws = 1.0;
    const float n = 40.0;
    [loop] for (float i = 0; i < n; i += 1) {
        float rr = sqrt((i + 0.5) / n) * r;
        float a = i * 2.39996;
        float4 s = A(uv + float2(cos(a), sin(a)) * rr * PX);
        float d = length(s.rgb - c.rgb);
        float w = exp(-d * d / (2.0 * t * t)) * exp(-rr * rr / (2.0 * r * r));
        acc += s * w; ws += w;
    }
    return acc / ws;
}
//@@@@
// @name Remove Grain
// @kind effect
// @category Noise & Grain
// @param strength "Noise Reduction" float 0 100 40
// @param radius "Radius" float 1 6 2
float4 effect(float2 uv) {
    float4 c = A(uv);
    float r = radius * REF;
    float t = 0.02 + strength / 400.0;
    float4 acc = c; float ws = 1.0;
    [unroll] for (int y = -2; y <= 2; y++) [unroll] for (int x = -2; x <= 2; x++) {
        if (x == 0 && y == 0) continue;
        float4 s = A(uv + float2(x, y) * PX * r * 0.5);
        float d = length(s.rgb - c.rgb);
        float w = exp(-d * d / (2.0 * t * t));
        acc += s * w; ws += w;
    }
    return lerp(c, acc / ws, saturate(strength / 50.0));
}
//@@@@
// @name Minimax
// @kind effect
// @category Channel
// @param op "Operation" choice 1 Minimum|Maximum
// @param radius "Radius" float 0 30 3
// @param chan "Channel" choice 0 Color|Alpha|Color and Alpha
float4 effect(float2 uv) {
    float4 c = A(uv);
    float r = radius * REF;
    if (r < 0.5) return c;
    float4 m = c;
    [loop] for (float i = 0; i < 32; i += 1) {
        float rr = r * (0.35 + 0.65 * frac(i * 0.618));
        float a = i * 2.39996;
        float4 s = A(uv + float2(cos(a), sin(a)) * rr * PX);
        m = op < 0.5 ? min(m, s) : max(m, s);
    }
    if (chan < 0.5) return float4(min(m.rgb, c.a), c.a);
    if (chan < 1.5) return float4(c.rgb * (m.a / max(c.a, 1e-4)), m.a);
    return m;
}
//@@@@
// @name Shift Channels
// @kind effect
// @category Channel
// @param tr "Take Red From" choice 0 Red|Green|Blue|Alpha|Luminance|Full|Off
// @param tg "Take Green From" choice 1 Red|Green|Blue|Alpha|Luminance|Full|Off
// @param tb "Take Blue From" choice 2 Red|Green|Blue|Alpha|Luminance|Full|Off
// @param ta "Take Alpha From" choice 3 Red|Green|Blue|Alpha|Luminance|Full|Off
float k_pick(float4 c, float which) {
    int s = (int)(which + 0.5);
    if (s == 0) return c.r; if (s == 1) return c.g; if (s == 2) return c.b; if (s == 3) return c.a;
    if (s == 4) return k_luma(c.rgb); if (s == 5) return 1.0; return 0.0;
}
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float4 o = float4(k_pick(c, tr), k_pick(c, tg), k_pick(c, tb), k_pick(c, ta));
    return k_pre(o);
}
//@@@@
// @name Hue/Saturation
// @kind effect
// @category Color Correction
// @param hue "Master Hue" float -180 180 0
// @param sat "Master Saturation" float -100 100 0
// @param light "Master Lightness" float -100 100 0
// @param colorize "Colorize" bool 0
// @param chue "Colorize Hue" float 0 360 30
// @param csat "Colorize Saturation" float 0 100 25
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x;
    if (colorize > 0.5) {
        float l = k_luma(c.rgb);
        x = k_hsv2rgb(float3(chue / 360.0, csat / 100.0, 1.0)) * l / max(k_luma(k_hsv2rgb(float3(chue / 360.0, csat / 100.0, 1.0))), 1e-3);
    } else {
        x = k_hue_rotate(c.rgb, hue);
        x = k_sat(x, 1.0 + sat / 100.0);
    }
    x = light >= 0 ? lerp(x, 1, light / 100.0) : x * (1 + light / 100.0);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Vibrance
// @kind effect
// @category Color Correction
// @param vib "Vibrance" float -100 100 30
// @param sat "Saturation" float -100 100 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float s = max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
    // Vibrance lifts dull colours more than vivid ones (and spares skin a little).
    float skin = saturate(1.0 - abs(k_rgb2hsv(c.rgb).x - 0.07) * 8.0) * 0.5;
    float k = 1.0 + sat / 100.0 + vib / 100.0 * (1.0 - s) * (1.0 - skin);
    return k_pre(float4(saturate(k_sat(c.rgb, k)), c.a));
}
//@@@@
// @name Exposure
// @kind effect
// @category Color Correction
// @param expo "Exposure" float -5 5 0
// @param offs "Offset" float -0.5 0.5 0
// @param gam "Gamma Correction" float 0.1 5 1
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 lin = pow(saturate(c.rgb), 2.2) * exp2(expo) + offs;
    float3 x = pow(saturate(lin), 1.0 / 2.2);
    x = pow(x, 1.0 / gam);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Photo Filter
// @kind effect
// @category Color Correction
// @param fcol "Color" color #EC8A00
// @param density "Density" float 0 100 25
// @param keep "Preserve Luminosity" bool 1
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 f = c.rgb * k_col(fcol) * 1.6;
    float3 x = lerp(c.rgb, f, density / 100.0);
    if (keep > 0.5) x *= k_luma(c.rgb) / max(k_luma(x), 1e-4);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Selective Color
// @kind effect
// @category Color Correction
// @param range "Colors" choice 0 Reds|Yellows|Greens|Cyans|Blues|Magentas|Whites|Neutrals|Blacks
// @param cyan "Cyan" float -100 100 0
// @param magenta "Magenta" float -100 100 0
// @param yellow "Yellow" float -100 100 0
// @param black "Black" float -100 100 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 h = k_rgb2hsv(c.rgb);
    float l = k_luma(c.rgb);
    int r = (int)(range + 0.5);
    float w;
    if (r < 6) {
        float target = r / 6.0;
        float d = abs(h.x - target); d = min(d, 1.0 - d);
        w = saturate(1.0 - d * 6.0) * h.y;
    } else if (r == 6) w = saturate((l - 0.6) * 2.5);
    else if (r == 7) w = saturate(1.0 - abs(l - 0.5) * 2.5) * (1.0 - h.y);
    else w = saturate((0.4 - l) * 2.5);
    // CMY+K adjustments: more cyan = less red, and so on.
    float3 x = c.rgb - float3(cyan, magenta, yellow) / 100.0 * w * 0.5;
    x -= black / 100.0 * w * 0.5;
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Shadow/Highlight
// @kind effect
// @category Color Correction
// @param shad "Shadow Amount" float 0 100 35
// @param high "Highlight Amount" float 0 100 0
// @param radius "Radius" float 1 60 20
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    // The neighbourhood's brightness decides how much to lift / pull back.
    float r = radius * REF;
    float area = k_luma(c.rgb);
    [loop] for (float i = 0; i < 16; i += 1) {
        float rr = sqrt((i + 0.5) / 16.0) * r;
        float a = i * 2.39996;
        area += k_luma(k_un(A(uv + float2(cos(a), sin(a)) * rr * PX)).rgb);
    }
    area /= 17.0;
    float lift = shad / 100.0 * pow(1.0 - area, 2.0);
    float pull = high / 100.0 * pow(area, 2.0);
    float3 x = c.rgb + (1.0 - c.rgb) * lift - c.rgb * pull * 0.6;
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Tritone
// @kind effect
// @category Color Correction
// @param hi "Highlights" color #FFFFFF
// @param mid "Midtones" color #7F6744
// @param lo "Shadows" color #000000
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float l = k_luma(c.rgb);
    float3 x = l < 0.5 ? lerp(k_col(lo), k_col(mid), l * 2.0) : lerp(k_col(mid), k_col(hi), l * 2.0 - 1.0);
    return k_pre(float4(lerp(x, c.rgb, blend / 100.0), c.a));
}
//@@@@
// @name Gradient Map
// @kind effect
// @category Color Correction
// @param c1 "Dark Color" color #10002A
// @param c2 "Middle Color" color #D0306A
// @param c3 "Light Color" color #FFE28A
// @param midpos "Middle Position" float 5 95 50
// @param cycle "Phase Shift" float 0 360 0
// @param cycles "Cycles" float 1 8 1
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float t = frac(k_luma(c.rgb) * cycles + cycle / 360.0 + 1.0);
    if (cycles < 1.01 && cycle < 0.01) t = k_luma(c.rgb);
    float m = midpos / 100.0;
    float3 x = t < m ? lerp(k_col(c1), k_col(c2), t / m) : lerp(k_col(c2), k_col(c3), (t - m) / (1.0 - m));
    return k_pre(float4(lerp(x, c.rgb, blend / 100.0), c.a));
}
//@@@@
// @name Bulge
// @kind effect
// @category Distort
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param hrad "Horizontal Radius (%)" float 1 100 25
// @param vrad "Vertical Radius (%)" float 1 100 25
// @param height "Bulge Height" float -4 4 1
float4 effect(float2 uv) {
    float2 c = float2(cx, cy) / 100.0;
    float2 d = (uv - c) / (float2(hrad, vrad) / 100.0 * float2(SIZE.y / SIZE.x, 1.0));
    float r = length(d);
    if (r >= 1.0) return A(uv);
    float k = height * 0.25 * (1.0 - r * r) * (1.0 - r * r);
    return A(c + (uv - c) * (1.0 - k));
}
//@@@@
// @name Polar Coordinates
// @kind effect
// @category Distort
// @param interp "Interpolation (%)" float 0 100 100
// @param ptype "Type of Conversion" choice 0 Rect to Polar|Polar to Rect
float4 effect(float2 uv) {
    float2 p;
    if (ptype < 0.5) {
        // Each point's angle and distance from the centre pick the source x and y.
        float2 d = k_asp(uv) - k_asp(float2(0.5, 0.5));
        float ang = frac(atan2(d.x, -d.y) / 6.2832 + 1.0);
        float rad = length(d) / 0.5;
        p = float2(ang, rad);
    } else {
        float ang = uv.x * 6.2832;
        float rad = uv.y * 0.5;
        float2 q = k_asp(float2(0.5, 0.5)) + float2(sin(ang), -cos(ang)) * rad;
        p = float2(q.x * SIZE.y / SIZE.x, q.y);
    }
    p = lerp(uv, p, interp / 100.0);
    return Ab(p);
}
//@@@@
// @name Ripple
// @kind effect
// @category Distort
// @param radius "Radius (%)" float 1 150 60
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param wavelen "Wave Width" float 4 400 40
// @param ampl "Wave Height" float 0 100 10
// @param speed "Wave Speed" float -10 10 1
// @param phase "Phase" float -360 360 0
float4 effect(float2 uv) {
    float2 d = k_asp(uv) - k_asp(float2(cx, cy) / 100.0);
    float l = length(d);
    float r = radius / 100.0;
    if (l >= r || l < 1e-5) return A(uv);
    float px = l * SIZE.y / REF;
    float w = sin((px / wavelen - TIME * speed) * 6.2832 + radians(phase));
    float fade = 1.0 - l / r;
    float2 off = d / l * w * ampl * REF * fade;
    return A(uv + off * PX);
}
//@@@@
// @name Warp
// @kind effect
// @category Distort
// @param style "Warp Style" choice 0 Arc|Bulge|Flag|Wave|Fish|Rise|Squeeze|Twist
// @param bend "Bend" float -100 100 40
// @param hd "Horizontal Distortion" float -100 100 0
// @param vd "Vertical Distortion" float -100 100 0
float4 effect(float2 uv) {
    float2 p = uv - 0.5;
    float b = bend / 100.0;
    int s = (int)(style + 0.5);
    float2 q = p;
    if (s == 0) q.y -= b * (0.25 - p.x * p.x) * 1.2;
    else if (s == 1) q *= 1.0 - b * (0.5 - length(p)) * 0.8;
    else if (s == 2) q.y -= b * sin(p.x * 6.2832) * 0.08;
    else if (s == 3) q.y -= b * sin(p.x * 6.2832 * 1.5) * 0.06 * (1.0 + 2.0 * p.y);
    else if (s == 4) q.y *= 1.0 + b * (0.25 - p.x * p.x) * 1.5;
    else if (s == 5) q.y -= b * p.x * 0.4;
    else if (s == 6) q.x *= 1.0 + b * (0.25 - p.y * p.y) * 2.0;
    else q = k_rot(p, b * 90.0 * (0.7 - length(p)));
    // Perspective-like distortions.
    q.x *= 1.0 + vd / 100.0 * p.y;
    q.y *= 1.0 + hd / 100.0 * p.x;
    return Ab(q + 0.5);
}
//@@@@
// @name Optics Compensation
// @kind effect
// @category Distort
// @param fov "Field of View" float 0 170 50
// @param reverse "Reverse Lens Distortion" bool 0
// @param cx "View Center X (%)" float 0 100 50
// @param cy "View Center Y (%)" float 0 100 50
float4 effect(float2 uv) {
    float2 c = float2(cx, cy) / 100.0;
    float2 d = k_asp(uv) - k_asp(c);
    float r = length(d);
    float f = radians(max(fov, 0.01)) * 0.5;
    float k = tan(f) / f;
    // Fisheye (barrel) or its correction (pincushion).
    float nr = reverse > 0.5 ? atan(r * 2.0 * tan(f)) / (2.0 * f) : tan(r * 2.0 * f) / (2.0 * tan(f));
    if (fov < 0.5) nr = r;
    float2 q = k_asp(c) + (r > 1e-5 ? d / r * nr : 0);
    return Ab(float2(q.x * SIZE.y / SIZE.x, q.y));
}
//@@@@
// @name Displacement Map
// @kind effect
// @category Distort
// @param src "Use For Displacement" choice 0 Luminance|Red|Green|Blue|Alpha
// @param hmax "Max Horizontal Displacement" float -200 200 20
// @param vmax "Max Vertical Displacement" float -200 200 20
// @param soft "Map Softness" float 0 20 2
float4 effect(float2 uv) {
    // The picture displaces itself: brighter (or redder...) pushes one way, darker the other.
    float2 sp = PX * max(soft * REF, 0.5);
    float4 m = (A(uv) + A(uv + float2(sp.x, 0)) + A(uv - float2(sp.x, 0)) + A(uv + float2(0, sp.y)) + A(uv - float2(0, sp.y))) / 5.0;
    m = k_un(m);
    int s = (int)(src + 0.5);
    float v = s == 0 ? k_luma(m.rgb) : s == 1 ? m.r : s == 2 ? m.g : s == 3 ? m.b : m.a;
    v = v * 2.0 - 1.0;
    return A(uv + float2(hmax, vmax) * v * REF * PX);
}
//@@@@
// @name Fractal Noise
// @kind effect
// @category Noise & Grain
// @param ntype "Fractal Type" choice 0 Basic|Turbulent Smooth|Turbulent Sharp
// @param contr "Contrast" float 0 400 100
// @param bright "Brightness" float -100 100 0
// @param scale "Scale" float 10 1000 100
// @param cplx "Complexity" float 1 8 6
// @param evo "Evolution" float -3600 3600 0
// @param ox "Offset X" float -2000 2000 0
// @param oy "Offset Y" float -2000 2000 0
// @param inv "Invert" bool 0
// @param op "Opacity" float 0 100 100
// @param mode "Blending Mode" choice 0 Normal|Add|Multiply|Screen|Overlay|Darken|Lighten|Difference
float4 effect(float2 uv) {
    float2 p = (uv * SIZE / REF + float2(ox, oy)) / scale;
    float e = evo / 360.0;
    float v = 0.0, a = 0.5;
    [loop] for (float i = 0.0; i < cplx && i < 8.0; i += 1.0) {
        float n = k_noise(p + float2(e * 1.7, e * 1.3) + i * 13.7);
        if (ntype > 0.5) n = abs(n * 2.0 - 1.0);
        if (ntype > 1.5) n = 1.0 - n;
        v += a * n;
        p = p * 2.02 + 3.1;
        a *= 0.5;
    }
    v = saturate((v - 0.5) * contr / 100.0 + 0.5 + bright / 100.0);
    if (inv > 0.5) v = 1.0 - v;
    return k_blend(A(uv), float3(v, v, v), op / 100.0, mode);
}
//@@@@
// @name Radio Waves
// @kind effect
// @category Generate
// @param cx "Producer Point X (%)" float 0 100 50
// @param cy "Producer Point Y (%)" float 0 100 50
// @param freq "Frequency (waves / s)" float 0.1 10 1
// @param speed "Expansion (% / s)" float 1 200 30
// @param life "Lifespan (s)" float 0.5 20 3
// @param thick "Stroke Width" float 0.5 40 4
// @param soft "Softness" float 0 40 4
// @param col "Color" color #FFFFFF
// @param op "Opacity" float 0 100 100
float4 effect(float2 uv) {
    float d = length(k_asp(uv) - k_asp(float2(cx, cy) / 100.0)) * SIZE.y / REF;
    float v = 0.0;
    float period = 1.0 / freq;
    [loop] for (float k = 0; k < 40; k += 1) {
        float born = floor(TIME / period) * period - k * period;
        float age = TIME - born;
        if (age < 0 || age > life) continue;
        float r = age * speed / 100.0 * 1080.0;
        float w = abs(d - r) - thick * 0.5;
        float ring = 1.0 - saturate(w / max(soft, 0.5));
        v = max(v, ring * (1.0 - age / life));
    }
    float a = v * op / 100.0;
    float4 b = A(uv);
    return b * (1 - a) + float4(k_col(col), 1) * a;
}
//@@@@
// @name Beam
// @kind effect
// @category Generate
// @param sx "Starting Point X (%)" float 0 100 20
// @param sy "Starting Point Y (%)" float 0 100 50
// @param ex "Ending Point X (%)" float 0 100 80
// @param ey "Ending Point Y (%)" float 0 100 50
// @param blen "Length (%)" float 0 100 40
// @param btime "Time (%)" float 0 100 50
// @param w0 "Starting Thickness" float 0 100 8
// @param w1 "Ending Thickness" float 0 100 8
// @param soft "Softness (%)" float 0 100 50
// @param inc "Inside Color" color #FFFFFF
// @param outc "Outside Color" color #6060FF
float4 effect(float2 uv) {
    float2 a = k_asp(float2(sx, sy) / 100.0), b = k_asp(float2(ex, ey) / 100.0);
    float2 q = k_asp(uv);
    float L = max(length(b - a), 1e-4);
    float2 dir = (b - a) / L;
    float t = dot(q - a, dir) / L;
    // The beam is a segment travelling from start to end.
    float head = btime / 100.0 * (1.0 + blen / 100.0);
    float tail = head - blen / 100.0;
    if (t < max(tail, 0.0) || t > min(head, 1.0)) return A(uv);
    float w = lerp(w0, w1, t) * REF / SIZE.y;
    float d = abs(dot(q - a, float2(-dir.y, dir.x)));
    float core = saturate(1.0 - d / max(w * 0.5, 1e-5));
    float glow = saturate(1.0 - d / max(w * (1.0 + soft / 25.0), 1e-5));
    float3 col = lerp(k_col(outc), k_col(inc), core);
    float alpha = max(core, glow * glow);
    float4 base = A(uv);
    return base * (1 - alpha) + float4(col, 1) * alpha;
}
//@@@@
// @name Fill
// @kind effect
// @category Generate
// @param col "Color" color #FF0000
// @param inv "Invert" bool 0
// @param feather "Feather" float 0 50 0
// @param op "Opacity" float 0 100 100
float4 effect(float2 uv) {
    // The clip's shape (its alpha) filled with a colour.
    float a = A(uv).a;
    if (feather > 0.0) {
        float s = 0; float r = feather * REF;
        [loop] for (float i = 0; i < 16; i += 1) {
            float ang = i * 0.3927;
            s += Ab(uv + float2(cos(ang), sin(ang)) * PX * r).a;
        }
        a = (a + s) / 17.0;
    }
    if (inv > 0.5) a = 1.0 - a;
    float4 f = float4(k_col(col), 1) * a;
    return lerp(A(uv), f, op / 100.0);
}
//@@@@
// @name Linear Color Key
// @kind effect
// @category Keying
// @param keyc "Key Color" color #00B140
// @param match "Match Colors" choice 0 Using RGB|Using Hue|Using Chroma
// @param tol "Matching Tolerance" float 0 100 15
// @param soft "Matching Softness" float 0 100 10
// @param keep "Key Operation" choice 0 Key Colors|Keep Colors
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 k = k_col(keyc);
    float d;
    if (match < 0.5) d = length(c.rgb - k) / 1.732;
    else if (match < 1.5) { float dh = abs(k_rgb2hsv(c.rgb).x - k_rgb2hsv(k).x); d = min(dh, 1 - dh) * 2 + (1 - saturate(k_rgb2hsv(c.rgb).y * 4)) * 0.5; }
    else d = length((c.rgb - k_luma(c.rgb)) - (k - k_luma(k))) * 1.5;
    float m = saturate((d - tol / 100.0) / max(soft / 100.0, 0.001));
    if (keep > 0.5) m = 1.0 - m;
    return A(uv) * m;
}
//@@@@
// @name Spill Suppressor
// @kind effect
// @category Keying
// @param spillc "Color To Suppress" color #00B140
// @param amount "Suppression" float 0 200 100
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 k = k_col(spillc);
    // Remove the part of the colour that leans toward the screen colour.
    float3 kc = k - k_luma(k);
    float kl = max(length(kc), 1e-3);
    float lean = max(dot(c.rgb - k_luma(c.rgb), kc / kl), 0.0);
    float3 x = c.rgb - kc / kl * lean * amount / 100.0;
    x += k_luma(c.rgb) - k_luma(x);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Simple Choker
// @kind effect
// @category Matte
// @param choke "Choke Matte" float -20 20 2
float4 effect(float2 uv) {
    // Positive shrinks the matte (the clip's alpha), negative grows it.
    float4 c = A(uv);
    float r = abs(choke) * REF;
    if (r < 0.25) return c;
    float m = c.a;
    [loop] for (float i = 0; i < 24; i += 1) {
        float ang = i * 0.2618;
        float a = Ab(uv + float2(cos(ang), sin(ang)) * PX * r).a;
        m = choke > 0 ? min(m, a) : max(m, a);
    }
    return c.a > 1e-4 ? c * (m / c.a) : (choke < 0 ? 0 : c);
}
//@@@@
// @name Matte Choker
// @kind effect
// @category Matte
// @param soft "Geometric Softness" float 0 20 4
// @param choke "Choke" float -100 100 50
// @param gray "Gray Level Softness" float 0 100 10
float4 effect(float2 uv) {
    // Soften the matte, then push its edge in or out with a contrast curve.
    float4 c = A(uv);
    float r = soft * REF;
    float a = c.a;
    if (r >= 0.5) {
        float s = c.a;
        [loop] for (float i = 0; i < 24; i += 1) {
            float rr = sqrt((i + 0.5) / 24.0) * r;
            float ang = i * 2.39996;
            s += Ab(uv + float2(cos(ang), sin(ang)) * rr * PX).a;
        }
        a = s / 25.0;
    }
    float g = max(gray / 100.0, 0.01);
    float t = 0.5 + choke / 200.0;
    float m = saturate((a - t) / g + 0.5);
    float4 col = k_un(c);
    return float4(col.rgb * m, m);
}
//@@@@
// @name Add Grain
// @kind effect
// @category Noise & Grain
// @param inten "Intensity" float 0 100 30
// @param size "Size" float 0.5 6 1
// @param soft "Softness" float 0 3 0.5
// @param sat "Saturation" float 0 100 0
// @param anim "Animation Speed" float 0 10 1
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float t = floor(TIME * 24.0 * anim);
    float2 p = uv * SIZE / (size * REF);
    float n1 = k_noise(p + t * 17.31) * 0.6 + k_noise(p * 2.03 + t * 7.7) * 0.4;
    float n2 = k_noise(p * 1.1 + 33.3 + t * 3.1), n3 = k_noise(p * 0.9 + 77.7 + t * 5.3);
    n1 = lerp(n1, 0.5, saturate(soft / 3.0) * 0.5);
    float3 g = (float3(n1, lerp(n1, n2, sat / 100.0), lerp(n1, n3, sat / 100.0)) - 0.5) * 2.0;
    // Grain shows most in the midtones.
    float l = k_luma(c.rgb);
    float w = 0.4 + 0.6 * (1.0 - abs(l - 0.5) * 2.0);
    float3 x = c.rgb + g * inten / 250.0 * w;
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name 3D Glasses
// @kind effect
// @category Perspective
// @param offs "Scene Convergence" float -50 50 8
// @param mode "3D View" choice 0 Red Blue|Red Green|Balanced Red Blue|Balanced Colored Red Blue
float4 effect(float2 uv) {
    // An anaglyph from the picture itself: the left eye shifted one way, the right the other.
    float2 d = float2(offs * REF * PX.x, 0);
    float4 l = k_un(A(uv - d)), r = k_un(A(uv + d));
    float3 o;
    if (mode < 0.5) o = float3(k_luma(l.rgb), 0, k_luma(r.rgb));
    else if (mode < 1.5) o = float3(k_luma(l.rgb), k_luma(r.rgb), 0);
    else if (mode < 2.5) o = float3(k_luma(l.rgb), k_luma(r.rgb) * 0.4, k_luma(r.rgb));
    else o = float3(l.r, r.g, r.b);
    return float4(o, max(l.a, r.a)) * float4(max(l.a, r.a).xxx, 1);
}
//@@@@
// @name Cylinder
// @kind effect
// @category Perspective
// @param radius "Radius (%)" float 10 100 50
// @param rot "Rotation" float -180 180 0
// @param light "Light Intensity" float 0 100 40
float4 effect(float2 uv) {
    // The picture wrapped around a vertical cylinder, seen from the front.
    float r = radius / 100.0 * 0.5;
    float x = (uv.x - 0.5);
    if (abs(x) > r) return 0;
    float ang = asin(x / r);
    float u = ang / 3.1416 + 0.5 + rot / 360.0;
    float4 c = A(float2(frac(u), uv.y));
    float shade = lerp(1.0, cos(ang), light / 100.0);
    return float4(c.rgb * shade, c.a);
}
//@@@@
// @name Sphere
// @kind effect
// @category Perspective
// @param radius "Radius (%)" float 10 100 45
// @param rotx "Rotation X" float -180 180 0
// @param roty "Rotation Y" float -180 180 0
// @param light "Light Intensity" float 0 100 50
float4 effect(float2 uv) {
    float2 q = (k_asp(uv) - k_asp(float2(0.5, 0.5))) / (radius / 100.0 * 0.5);
    float r2 = dot(q, q);
    if (r2 > 1.0) return 0;
    float3 n = float3(q, -sqrt(1.0 - r2));
    // Longitude / latitude of the point on the ball, turned by the rotations.
    float lon = atan2(n.x, -n.z) + radians(roty);
    float lat = asin(clamp(n.y, -1, 1)) + radians(rotx);
    float2 tex = float2(frac(lon / 6.2832 + 0.5), saturate(lat / 3.1416 + 0.5));
    float4 c = A(tex);
    float shade = lerp(1.0, saturate(dot(-n, normalize(float3(-0.4, -0.5, 0.75))) * 1.2), light / 100.0);
    float spec = pow(saturate(dot(reflect(float3(0, 0, 1), n), normalize(float3(0.4, 0.5, -0.75)))), 30.0) * light / 100.0;
    return float4(min(c.rgb * shade + spec * c.a, c.a), c.a);
}
//@@@@
// @name Rain
// @kind effect
// @category Simulation
// @param amount "Amount" float 0 100 50
// @param speed "Speed" float 0 300 100
// @param angle "Angle" float -45 45 10
// @param dropsize "Drop Size" float 0.5 5 1.5
// @param op "Opacity" float 0 100 50
float4 effect(float2 uv) {
    float4 base = A(uv);
    float2 p = uv * SIZE / REF;
    p = k_rot(p, -angle);
    float v = 0.0;
    [unroll] for (int layer = 0; layer < 3; layer++) {
        float sc = 1.0 + layer * 0.6;
        float colw = 6.0 * sc;
        float col = floor(p.x / colw);
        float h = k_hash(float2(col, layer));
        if (h > amount / 100.0) continue;
        float fall = TIME * speed * 12.0 / sc + h * 1000.0;
        float y = frac((p.y + fall) / (200.0 * sc));
        float streak = saturate(1.0 - y * (20.0 / dropsize)) ;
        float xw = 1.0 - saturate(abs(frac(p.x / colw) - 0.5) * colw / (dropsize * 0.7));
        v = max(v, streak * xw / sc);
    }
    float a = v * op / 100.0;
    return base * (1 - a) + float4(0.85, 0.9, 1.0, 1) * a;
}
//@@@@
// @name Snow
// @kind effect
// @category Simulation
// @param amount "Amount" float 0 100 50
// @param speed "Speed" float 0 200 50
// @param flake "Flake Size" float 0.5 10 3
// @param wind "Wind" float -100 100 10
// @param op "Opacity" float 0 100 80
float4 effect(float2 uv) {
    float4 base = A(uv);
    float2 p = uv * SIZE / REF;
    float v = 0.0;
    [unroll] for (int layer = 0; layer < 3; layer++) {
        float sc = 1.0 + layer * 0.8;
        float cell = 40.0 * sc;
        float2 q = p + float2(-TIME * wind * 2.0 / sc, -TIME * speed * 3.0 / sc);
        float2 id = floor(q / cell);
        float2 f = frac(q / cell);
        float h = k_hash(id + layer * 7.1);
        if (h > amount / 100.0) continue;
        float2 c = k_hash2(id + layer * 3.3) * 0.8 + 0.1;
        c.x += sin(TIME * 1.3 + h * 6.2832) * 0.08;
        float d = length((f - c) * cell) / (flake / sc);
        v = max(v, saturate(1.0 - d) / (0.6 + layer * 0.4));
    }
    float a = saturate(v) * op / 100.0;
    return base * (1 - a) + float4(1, 1, 1, 1) * a;
}
//@@@@
// @name Cartoon
// @kind effect
// @category Stylize
// @param levels "Shading Steps" float 2 16 5
// @param edge "Edge Threshold" float 0 100 30
// @param ewidth "Edge Width" float 0.5 5 1.5
// @param dark "Edge Darkness" float 0 100 90
// @param smoothing "Detail Smoothing" float 0 10 3
float4 effect(float2 uv) {
    // Flatten the colours (smooth, then step the brightness) and ink the edges.
    float4 c = A(uv);
    float r = smoothing * REF;
    float4 s = c; float n = 1;
    [loop] for (float i = 0; i < 16; i += 1) {
        float rr = sqrt((i + 0.5) / 16.0) * r;
        float a = i * 2.39996;
        float4 t = A(uv + float2(cos(a), sin(a)) * rr * PX);
        float w = length(t.rgb - c.rgb) < 0.25 ? 1.0 : 0.0;
        s += t * w; n += w;
    }
    s = k_un(s / n);
    float l = k_luma(s.rgb);
    float q = floor(l * levels) / max(levels - 1.0, 1.0);
    float3 col = s.rgb * (q / max(l, 1e-3));
    float2 p = PX * ewidth * REF;
    float gx = k_luma(A(uv + float2(p.x, 0)).rgb) - k_luma(A(uv - float2(p.x, 0)).rgb);
    float gy = k_luma(A(uv + float2(0, p.y)).rgb) - k_luma(A(uv - float2(0, p.y)).rgb);
    float e = saturate((length(float2(gx, gy)) - (1.0 - edge / 100.0) * 0.4) * 8.0);
    col *= 1.0 - e * dark / 100.0;
    return float4(saturate(col) * c.a, c.a);
}
//@@@@
// @name Motion Tile
// @kind effect
// @category Stylize
// @param tx "Tile Center X (%)" float 0 100 50
// @param ty "Tile Center Y (%)" float 0 100 50
// @param tw "Tile Width (%)" float 5 100 50
// @param th "Tile Height (%)" float 5 100 50
// @param mirror "Mirror Edges" bool 0
// @param phase "Phase" float -360 360 0
// @param hphase "Horizontal Phase Shift" bool 0
float4 effect(float2 uv) {
    float2 size = float2(tw, th) / 100.0;
    float2 p = (uv - float2(tx, ty) / 100.0) / size + 0.5;
    float row = floor(p.y), colm = floor(p.x);
    if (hphase > 0.5) p.y += fmod(colm, 2.0) * phase / 360.0;
    else p.x += fmod(row, 2.0) * phase / 360.0;
    float2 f = frac(p);
    if (mirror > 0.5) {
        float2 cell = floor(p);
        f = lerp(f, 1.0 - f, fmod(abs(cell), 2.0));
    }
    return A(f);
}
//@@@@
// @name Scatter
// @kind effect
// @category Stylize
// @param amount "Scatter Amount" float 0 100 10
// @param grain "Grain" choice 0 Both|Horizontal|Vertical
// @param animate "Randomize Every Frame" bool 0
float4 effect(float2 uv) {
    float t = animate > 0.5 ? floor(TIME * 30.0) : 0.0;
    float2 h = k_hash2(floor(uv * SIZE) + t * 13.1) * 2.0 - 1.0;
    if (grain > 0.5 && grain < 1.5) h.y = 0;
    if (grain > 1.5) h.x = 0;
    return A(uv + h * amount * REF * PX);
}
//@@@@
// @name Kaleidoscope
// @kind effect
// @category Stylize
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param segs "Segments" float 2 24 6
// @param rot "Rotation" float -360 360 0
float4 effect(float2 uv) {
    float2 c = k_asp(float2(cx, cy) / 100.0);
    float2 d = k_asp(uv) - c;
    float n = floor(segs);
    float seg = 6.2832 / n;
    float a = atan2(d.y, d.x) + radians(rot);
    a = fmod(a + 62.832, seg);
    if (a > seg * 0.5) a = seg - a;
    float2 q = c + float2(cos(a), sin(a)) * length(d);
    return A(frac(float2(q.x * SIZE.y / SIZE.x, q.y)));
}
//@@@@
// @name Halftone
// @kind effect
// @category Stylize
// @param dotsize "Dot Size" float 2 60 10
// @param angle "Angle" float -90 90 45
// @param ctype "Colors" choice 0 Original Colors|Black and White|CMY
float4 effect(float2 uv) {
    float4 c = A(uv);
    float s = dotsize * REF;
    float2 p = k_rot(uv * SIZE, angle);
    float2 cell = (floor(p / s) + 0.5) * s;
    float2 center = k_rot(cell, -angle) / SIZE;
    float4 cc = k_un(A(center));
    float l = k_luma(cc.rgb);
    float d = length(p - cell) / (s * 0.7071);
    if (ctype < 0.5) {
        float m = saturate((sqrt(l) - d) * s * 0.5);
        return float4(cc.rgb * m, 1) * c.a;
    }
    if (ctype < 1.5) {
        float m = saturate((sqrt(1.0 - l) - d) * s * 0.5);
        return float4((1.0 - m).xxx, 1) * c.a;
    }
    // One screen per ink, at its own angle.
    float3 ink = 1.0 - cc.rgb;
    float3 o = 1;
    [unroll] for (int k = 0; k < 3; k++) {
        float2 pk = k_rot(uv * SIZE, angle + k * 30.0);
        float2 ck = (floor(pk / s) + 0.5) * s;
        float dk = length(pk - ck) / (s * 0.7071);
        float iv = k == 0 ? ink.r : k == 1 ? ink.g : ink.b;
        float m = saturate((sqrt(iv) - dk) * s * 0.5);
        if (k == 0) o.r -= m; else if (k == 1) o.g -= m; else o.b -= m;
    }
    return float4(saturate(o), 1) * c.a;
}
//@@@@
// @name Chromatic Aberration
// @kind effect
// @category Stylize
// @param amount "Amount" float 0 50 4
// @param angle "Angle" float -180 180 0
// @param radial "Radial" bool 1
float4 effect(float2 uv) {
    float2 d = radial > 0.5 ? (uv - 0.5) * 2.0 : float2(cos(radians(angle)), sin(radians(angle)));
    float2 o = d * amount * REF * PX;
    float4 c = A(uv);
    float r = A(uv + o).r, b = A(uv - o).b;
    return float4(min(r, c.a), c.g, min(b, c.a), c.a);
}
//@@@@
// @name Digital Glitch
// @kind effect
// @category Stylize
// @param amount "Amount" float 0 100 30
// @param block "Block Size" float 4 200 40
// @param speed "Speed" float 0 30 10
// @param split "Color Split" float 0 40 6
float4 effect(float2 uv) {
    float t = floor(TIME * speed);
    float row = floor(uv.y * SIZE.y / (block * REF * 0.5));
    float h = k_hash(float2(row, t));
    float on = h < amount / 100.0 ? 1.0 : 0.0;
    float shift = (k_hash(float2(row, t + 7.0)) - 0.5) * 0.2 * on;
    float2 p = float2(frac(uv.x + shift + 1.0), uv.y);
    float2 o = float2(split * REF * PX.x * on, 0);
    float4 c = A(p);
    float r = A(p + o).r, b = A(p - o).b;
    // A few blocks lose their colour or get posterized.
    float2 cell = floor(uv * SIZE / (block * REF));
    float bh = k_hash(cell + t);
    float3 col = float3(min(r, c.a), c.g, min(b, c.a));
    if (bh < amount / 400.0) col = floor(col * 3.0) / 3.0;
    return float4(col, c.a);
}
//@@@@
// @name Card Flip Wipe
// @kind transition
// @category Wipe
// @param cols "Columns" float 2 40 10
// @param rows "Rows" float 1 30 6
float4 transition(float2 uv) {
    // A grid of cards turning over one after another (left to right), the old clip on
    // their front and the new one on their back.
    float2 g = float2(floor(cols), floor(rows));
    float2 cell = floor(uv * g);
    float2 f = frac(uv * g);
    float delay = (cell.x / g.x) * 0.6 + k_hash(cell) * 0.2;
    float t = saturate((PROGRESS - delay) / 0.3);
    float w = abs(cos(t * 3.1416));
    float u = (f.x - 0.5) / max(w, 1e-3) + 0.5;
    if (u < 0 || u > 1) return 0;
    float2 src = (cell + float2(u, f.y)) / g;
    return t < 0.5 ? A(src) : B(src);
}
//@@@@
// @name Glass Wipe
// @kind transition
// @category Wipe
// @param amount "Softness" float 0 100 40
float4 transition(float2 uv) {
    // The new clip is revealed through a rippling sheet of glass.
    float edge = PROGRESS * 1.4 - 0.2;
    float d = uv.x + (k_noise(uv * 6.0) - 0.5) * 0.15 - edge;
    float band = saturate(1.0 - abs(d) / (0.05 + amount / 400.0));
    float2 off = float2(k_noise(uv * 18.0 + PROGRESS * 4.0) - 0.5, k_noise(uv * 18.0 + 9.0) - 0.5) * 0.06 * band;
    return d < 0 ? B(uv + off) : A(uv + off);
}
//@@@@
// @name Grid Wipe
// @kind transition
// @category Wipe
// @param cols "Cells Across" float 2 40 12
float4 transition(float2 uv) {
    float n = floor(cols);
    float2 g = float2(n, max(floor(n * SIZE.y / SIZE.x), 1.0));
    float2 f = abs(frac(uv * g) - 0.5) * 2.0;
    float2 cell = floor(uv * g);
    // Squares of the new clip grow from each cell's centre, a little after their neighbours.
    float delay = length(cell / g - 0.5) * 0.5;
    float s = saturate((PROGRESS - delay) / 0.5);
    return max(f.x, f.y) < s ? B(uv) : A(uv);
}
//@@@@
// @name Light Wipe
// @kind transition
// @category Wipe
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param glowc "Light Color" color #FFF4D0
float4 transition(float2 uv) {
    float d = length(k_asp(uv) - k_asp(float2(cx, cy) / 100.0));
    float r = PROGRESS * 1.25;
    float4 o = d < r ? B(uv) : A(uv);
    float ring = exp(-abs(d - r) * 40.0) * sin(PROGRESS * 3.1416);
    o.rgb = min(o.rgb + k_col(glowc) * ring * o.a, o.a);
    return o;
}
//@@@@
// @name Twister
// @kind transition
// @category 3D Motion
float4 transition(float2 uv) {
    // The picture turns over like a ribbon, the twist travelling down the frame.
    float ang = saturate(PROGRESS * 1.6 - uv.y * 0.6) * 3.1416;
    float w = cos(ang);
    float u = (uv.x - 0.5) / max(abs(w), 1e-3) + 0.5;
    if (u < 0 || u > 1) return 0;
    float2 src = float2(w < 0 ? 1.0 - u : u, uv.y);
    float shade = 0.6 + 0.4 * abs(w);
    float4 c = w >= 0 ? A(src) : B(float2(1.0 - src.x, src.y));
    return float4(c.rgb * shade, c.a);
}
//@@@@
// @name Sawtooth Wipe
// @kind transition
// @category Wipe
// @param teeth "Teeth" float 2 40 12
float4 transition(float2 uv) {
    // Two jagged edges close in from the sides.
    float tooth = abs(frac(uv.y * floor(teeth)) - 0.5) * 2.0;
    float d = abs(uv.x - 0.5) * 2.0;
    float edge = (1.0 - PROGRESS) * 1.2 - 0.1;
    return d + tooth * 0.1 > edge ? B(uv) : A(uv);
}
//@@@@
// @name Line Sweep
// @kind transition
// @category Wipe
// @param angle "Direction" float -180 180 45
// @param thick "Line Width (%)" float 0 50 6
float4 transition(float2 uv) {
    float2 dir = float2(cos(radians(angle)), sin(radians(angle)));
    float x = dot(uv - 0.5, dir) / 1.414 + 0.5;
    float stripes = frac(dot(uv * SIZE / REF, float2(-dir.y, dir.x)) / 40.0);
    float edge = PROGRESS * (1.0 + thick / 50.0) - thick / 100.0 * stripes;
    return x < edge ? B(uv) : A(uv);
}
//@@@@
// @name Scale Wipe
// @kind transition
// @category Wipe
// @param dir "Direction" choice 0 Left|Right|Up|Down
float4 transition(float2 uv) {
    // The old clip is stretched off the frame, uncovering the new one.
    float p = PROGRESS;
    float2 q = uv;
    float c = dir < 0.5 ? uv.x : dir < 1.5 ? 1.0 - uv.x : dir < 2.5 ? uv.y : 1.0 - uv.y;
    float s = c / max(1.0 - p, 1e-4);
    if (s > 1.0) return B(uv);
    if (dir < 0.5) q.x = s; else if (dir < 1.5) q.x = 1.0 - s; else if (dir < 2.5) q.y = s; else q.y = 1.0 - s;
    return A(q);
}
//@@@@
// @name Radial Scale Wipe
// @kind transition
// @category Iris
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
float4 transition(float2 uv) {
    // A growing circle of the new clip, magnified at first and settling to normal.
    float2 c = float2(cx, cy) / 100.0;
    float d = length(k_asp(uv) - k_asp(c));
    float r = PROGRESS * 1.2;
    if (d > r) return A(uv);
    float zoom = lerp(0.5, 1.0, PROGRESS);
    float4 o = B(c + (uv - c) * zoom);
    float rim = saturate(1.0 - (r - d) * 30.0);
    o.rgb = lerp(o.rgb, o.a, rim * 0.5);
    return o;
}
//@@@@
// @name Light Sweep
// @kind effect
// @category Generate
// @param pos "Position (%)" float -50 150 50
// @param angle "Direction" float -180 180 30
// @param shape "Shape" choice 1 Linear|Smooth|Sharp
// @param width "Width (%)" float 1 100 12
// @param inten "Sweep Intensity" float 0 300 80
// @param edge "Edge Intensity" float 0 500 0
// @param edgew "Edge Thickness (px)" float 0.5 40 4
// @param lcol "Light Color" color #FFFFFF
// @param speed "Auto Sweep (passes / s)" float 0 5 0
// @param recept "Light Reception" choice 0 Add|Composite|Cutout
float4 effect(float2 uv) {
    // A band of light crossing the picture: at Position (keyframe it), or travelling
    // by itself when Auto Sweep is above 0. Edge Intensity lights the outline of the
    // clip's own shape (where its transparency changes) inside the band.
    float2 dir = float2(cos(radians(angle)), sin(radians(angle)));
    float2 q = k_asp(uv) - k_asp(float2(0.5, 0.5));
    float span = (abs(dir.x) * SIZE.x / SIZE.y + abs(dir.y)) * 0.5;
    float p = speed > 0.0 ? frac(TIME * speed) * 1.6 - 0.3 : pos / 100.0;
    float x = dot(q, dir) / max(span, 1e-4) * 0.5 + 0.5;
    float d = abs(x - p) / max(width / 200.0, 1e-4);
    float band;
    if (shape < 0.5) band = saturate(1.0 - d);
    else if (shape < 1.5) band = exp(-d * d * 2.5);
    else band = d < 1.0 ? 1.0 : 0.0;
    float4 c = A(uv);
    // The shape's edge: how much more opaque this pixel is than the most transparent
    // point within the edge thickness (1 on the outline, fading inwards).
    float rim = 0.0;
    if (edge > 0.0 && c.a > 0.001) {
        float kr = edgew * REF;
        float klo = c.a;
        [loop] for (float ki = 0; ki < 24; ki += 1) {
            float2 ko = float2(cos(ki * 0.2618), sin(ki * 0.2618)) * PX * kr;
            klo = min(klo, min(Ab(uv + ko).a, Ab(uv + ko * 0.5).a));
        }
        rim = saturate(c.a - klo);
    }
    float l = band * inten / 100.0 + rim * band * edge / 100.0;
    float3 light = k_col(lcol) * l;
    if (recept < 0.5) return float4(min(c.rgb + light * c.a, c.a), c.a);
    if (recept < 1.5) {
        // Light over the picture, also where it's transparent.
        float la = saturate(band * inten / 100.0);
        float oa = c.a + la * (1.0 - c.a);
        return float4(min(c.rgb + light * c.a + k_col(lcol) * la * (1.0 - c.a), oa), oa);
    }
    // Only the light, cut to the picture's shape.
    return float4(saturate(light) * c.a, saturate(l) * c.a);
}
