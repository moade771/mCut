// @name Levels
// @kind effect
// @category Adjust
// @param in_black "Input Black" float 0 254 0
// @param in_white "Input White" float 1 255 255
// @param gamma "Gamma" float 0.1 10 1
// @param out_black "Output Black" float 0 255 0
// @param out_white "Output White" float 0 255 255
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = saturate((c.rgb * 255.0 - in_black) / max(in_white - in_black, 1.0));
    x = pow(x, 1.0 / max(gamma, 0.01));
    x = (out_black + x * (out_white - out_black)) / 255.0;
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name ProcAmp
// @kind effect
// @category Adjust
// @param bright "Brightness" float -100 100 0
// @param contr "Contrast" float 0 200 100
// @param hue "Hue" float -180 180 0
// @param sat "Saturation" float 0 200 100
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = c.rgb + bright / 100.0;
    x = (x - 0.5) * contr / 100.0 + 0.5;
    x = k_hue_rotate(saturate(x), hue);
    x = k_sat(x, sat / 100.0);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Lighting Effects
// @kind effect
// @category Adjust
// @param ltype "Light Type" choice 0 Spotlight|Omni|Directional
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param radius "Radius (%)" float 1 200 50
// @param angle "Angle" float -180 180 45
// @param intensity "Intensity" float 0 300 100
// @param lcol "Light Color" color #FFFFFF
// @param ambient "Ambience" float 0 100 20
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float2 d = k_asp(uv) - k_asp(float2(cx, cy) / 100.0);
    float l;
    if (ltype < 0.5) {
        // An oval spot pointing along `angle`.
        float2 r = k_rot(d, -angle);
        r.x *= 0.6;
        l = saturate(1.0 - length(r) / (radius / 100.0));
        l = l * l * (3.0 - 2.0 * l);
    } else if (ltype < 1.5) {
        l = saturate(1.0 - length(d) / (radius / 100.0));
    } else {
        float2 dir = float2(cos(radians(angle)), sin(radians(angle)));
        l = saturate(0.5 + dot(uv - 0.5, dir));
    }
    float3 light = ambient / 100.0 + k_col(lcol) * l * intensity / 100.0;
    return k_pre(float4(saturate(c.rgb * light), c.a));
}
//@@@@
// @name Convolution Kernel
// @kind effect
// @category Adjust
// @param m11 "M11" float -30 30 0
// @param m12 "M12" float -30 30 0
// @param m13 "M13" float -30 30 0
// @param m21 "M21" float -30 30 0
// @param m22 "M22" float -30 30 1
// @param m23 "M23" float -30 30 0
// @param m31 "M31" float -30 30 0
// @param m32 "M32" float -30 30 0
// @param m33 "M33" float -30 30 0
// @param offs "Offset" float -255 255 0
// @param scale "Scale" float -100 100 1
float4 effect(float2 uv) {
    float2 p = PX * max(1.0, REF);
    float4 o = A(uv);
    float3 s = 0;
    s += k_un(A(uv + float2(-p.x, -p.y))).rgb * m11 + k_un(A(uv + float2(0, -p.y))).rgb * m12 + k_un(A(uv + float2(p.x, -p.y))).rgb * m13;
    s += k_un(A(uv + float2(-p.x, 0))).rgb * m21 + k_un(o).rgb * m22 + k_un(A(uv + float2(p.x, 0))).rgb * m23;
    s += k_un(A(uv + float2(-p.x, p.y))).rgb * m31 + k_un(A(uv + float2(0, p.y))).rgb * m32 + k_un(A(uv + float2(p.x, p.y))).rgb * m33;
    float sc = abs(scale) < 0.01 ? 1.0 : scale;
    s = s / sc + offs / 255.0;
    return k_pre(float4(saturate(s), o.a));
}
//@@@@
// @name Extract
// @kind effect
// @category Adjust
// @param blackin "Black Input Level" float 0 255 0
// @param whitein "White Input Level" float 0 255 128
// @param soft "Softness" float 0 100 10
// @param inv "Invert" bool 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float l = k_luma(c.rgb) * 255.0;
    float s = soft * 1.28 + 0.5;
    float v = saturate((l - blackin + s) / s) * saturate((whitein - l + s) / s);
    if (inv > 0.5) v = 1.0 - v;
    return float4(v, v, v, 1) * c.a;
}
//@@@@
// @name Channel Mixer
// @kind effect
// @category Adjust
// @param m_rr "Red-Red" float -200 200 100
// @param m_rg "Red-Green" float -200 200 0
// @param m_rb "Red-Blue" float -200 200 0
// @param m_rc "Red-Const" float -200 200 0
// @param m_gr "Green-Red" float -200 200 0
// @param m_gg "Green-Green" float -200 200 100
// @param m_gb "Green-Blue" float -200 200 0
// @param m_gc "Green-Const" float -200 200 0
// @param m_br "Blue-Red" float -200 200 0
// @param m_bg "Blue-Green" float -200 200 0
// @param m_bb "Blue-Blue" float -200 200 100
// @param m_bc "Blue-Const" float -200 200 0
// @param mono "Monochrome" bool 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = c.rgb;
    float3 o = float3(dot(x, float3(m_rr, m_rg, m_rb)) + m_rc, dot(x, float3(m_gr, m_gg, m_gb)) + m_gc, dot(x, float3(m_br, m_bg, m_bb)) + m_bc) / 100.0;
    if (mono > 0.5) o = o.rrr;
    return k_pre(float4(saturate(o), c.a));
}
//@@@@
// @name Directional Blur
// @kind effect
// @category Blur & Sharpen
// @param direction "Direction" float -180 180 0
// @param len "Blur Length" float 0 200 10
// @downscale len 12
float4 effect(float2 uv) {
    float r = len * REF;
    if (r < 0.5) return A(uv);
    float2 dir = float2(sin(radians(direction)), -cos(radians(direction))) * PX;
    float4 acc = 0; float n = 0;
    float steps = min(ceil(r), 64.0);
    [loop] for (float i = -steps; i <= steps; i += 1.0) {
        acc += A(uv + dir * (i * r / steps));
        n += 1.0;
    }
    return acc / n;
}
//@@@@
// @name Fast Blur
// @kind effect
// @category Blur & Sharpen
// @param radius "Blurriness" float 0 200 10
// @param dims "Blur Dimensions" choice 0 Horizontal and Vertical|Horizontal|Vertical
// @passes 2
// @downscale radius 4
float4 effect(float2 uv) {
    bool horiz = PASS < 0.5;
    if ((horiz && dims > 1.5) || (!horiz && dims > 0.5 && dims < 1.5)) return A(uv);
    float r = radius * REF;
    if (r < 0.5) return A(uv);
    float2 dir = horiz ? float2(PX.x, 0) : float2(0, PX.y);
    // A box blur: cheap and even.
    float steps = min(ceil(r / 2.0), 48.0);
    float4 acc = 0;
    [loop] for (float i = -steps; i <= steps; i += 1.0) acc += A(uv + dir * (i * r / steps));
    return acc / (2.0 * steps + 1.0);
}
//@@@@
// @name Camera Blur
// @kind effect
// @category Blur & Sharpen
// @param amount "Percent Blur" float 0 100 10
// @downscale amount 6
float4 effect(float2 uv) {
    float r = amount * REF;
    if (r < 0.5) return A(uv);
    // A round lens blur: samples spread over a disk (golden-angle spiral).
    float4 acc = 0;
    const float n = 64.0;
    [loop] for (float i = 0.0; i < n; i += 1.0) {
        float rr = sqrt((i + 0.5) / n) * r;
        float a = i * 2.39996;
        acc += A(uv + float2(cos(a), sin(a)) * rr * PX);
    }
    return acc / n;
}
//@@@@
// @name Channel Blur
// @kind effect
// @category Blur & Sharpen
// @param cb_rb "Red Blurriness" float 0 100 0
// @param cb_gb "Green Blurriness" float 0 100 0
// @param cb_bb "Blue Blurriness" float 0 100 10
// @param cb_ab "Alpha Blurriness" float 0 100 0
// @param dims "Blur Dimensions" choice 0 Horizontal and Vertical|Horizontal|Vertical
// @passes 2
float4 effect(float2 uv) {
    bool horiz = PASS < 0.5;
    if ((horiz && dims > 1.5) || (!horiz && dims > 0.5 && dims < 1.5)) return A(uv);
    float2 dir = horiz ? float2(PX.x, 0) : float2(0, PX.y);
    float4 r = float4(cb_rb, cb_gb, cb_bb, cb_ab) * REF;
    float m = max(max(r.x, r.y), max(r.z, r.w));
    if (m < 0.5) return A(uv);
    float4 k = 1.0 / (2.0 * max(r / 2.0, 0.5) * max(r / 2.0, 0.5));
    float4 acc = A(uv), ws = 1;
    float steps = min(ceil(m * 1.5), 96.0);
    [loop] for (float i = 1.0; i <= steps; i += 1.0) {
        float4 w = exp(-i * i * k) * (r > 0.5 ? 1.0 : 0.0);
        acc += (A(uv + dir * i) + A(uv - dir * i)) * w;
        ws += 2.0 * w;
    }
    return acc / ws;
}
//@@@@
// @name Unsharp Mask
// @kind effect
// @category Blur & Sharpen
// @param amount "Amount" float 0 500 50
// @param radius "Radius" float 0.1 100 2
// @param thresh "Threshold" float 0 255 0
// @passes 3
float4 effect(float2 uv) {
    // Passes 0 and 1 blur the picture; pass 2 pushes the original away from the blur.
    if (PASS > 1.5) {
        float4 o = B(uv), b = A(uv);
        float4 d = o - b;
        float t = thresh / 255.0;
        float m = abs(k_luma(d.rgb)) > t ? amount / 100.0 : 0.0;
        float4 r = o + d * m;
        r.a = o.a;
        r.rgb = clamp(r.rgb, 0, r.a);
        return r;
    }
    float2 dir = PASS < 0.5 ? float2(PX.x, 0) : float2(0, PX.y);
    float r = max(radius * REF, 0.3);
    float k = 1.0 / (2.0 * r * r);
    float4 acc = A(uv); float ws = 1;
    [loop] for (float i = 1.0; i <= r * 3.0 && i < 96.0; i += 1.0) {
        float w = exp(-i * i * k);
        acc += (A(uv + dir * i) + A(uv - dir * i)) * w;
        ws += 2.0 * w;
    }
    return acc / ws;
}
//@@@@
// @name Compound Blur
// @kind effect
// @category Blur & Sharpen
// @param maxb "Maximum Blur" float 0 100 20
// @param inv "Invert Blur" bool 0
float4 effect(float2 uv) {
    // Brighter areas blur more (or less, inverted).
    float l = k_luma(k_un(A(uv)).rgb);
    if (inv > 0.5) l = 1.0 - l;
    float r = maxb * REF * l;
    if (r < 0.5) return A(uv);
    float4 acc = 0;
    const float n = 32.0;
    [loop] for (float i = 0.0; i < n; i += 1.0) {
        float rr = sqrt((i + 0.5) / n) * r;
        float a = i * 2.39996;
        acc += A(uv + float2(cos(a), sin(a)) * rr * PX);
    }
    return acc / n;
}
//@@@@
// @name Reduce Interlace Flicker
// @kind effect
// @category Blur & Sharpen
// @param soft "Softness" float 0 10 1
float4 effect(float2 uv) {
    float2 d = float2(0, PX.y * max(soft, 0.01) * REF);
    float w = saturate(soft / 2.0);
    return A(uv) * (1.0 - w) + (A(uv + d) + A(uv - d)) * (w * 0.5);
}
//@@@@
// @name Arithmetic
// @kind effect
// @category Channel
// @param op "Operator" choice 3 And|Or|Xor|Add|Subtract|Difference|Min|Max|Block Above|Block Below|Slice|Multiply|Screen
// @param rv "Red Value" float 0 255 0
// @param gv "Green Value" float 0 255 0
// @param bv "Blue Value" float 0 255 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 v = float3(rv, gv, bv) / 255.0;
    uint3 ci = (uint3)(c.rgb * 255.0 + 0.5), vi = (uint3)(v * 255.0 + 0.5);
    float3 o = c.rgb;
    int m = (int)(op + 0.5);
    if (m == 0) o = (float3)(ci & vi) / 255.0;
    else if (m == 1) o = (float3)(ci | vi) / 255.0;
    else if (m == 2) o = (float3)(ci ^ vi) / 255.0;
    else if (m == 3) o = c.rgb + v;
    else if (m == 4) o = c.rgb - v;
    else if (m == 5) o = abs(c.rgb - v);
    else if (m == 6) o = min(c.rgb, v);
    else if (m == 7) o = max(c.rgb, v);
    else if (m == 8) o = c.rgb > v ? 0 : c.rgb;
    else if (m == 9) o = c.rgb < v ? 0 : c.rgb;
    else if (m == 10) o = c.rgb > v ? 1 : 0;
    else if (m == 11) o = c.rgb * v;
    else o = 1 - (1 - c.rgb) * (1 - v);
    return k_pre(float4(saturate(o), c.a));
}
//@@@@
// @name Set Matte
// @kind effect
// @category Channel
// @param src "Use For Matte" choice 4 Red|Green|Blue|Alpha|Luminance|Hue|Lightness|Saturation|Full|Off
// @param inv "Invert Matte" bool 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 h = k_rgb2hsv(c.rgb);
    float m = c.a;
    int s = (int)(src + 0.5);
    if (s == 0) m = c.r; else if (s == 1) m = c.g; else if (s == 2) m = c.b; else if (s == 3) m = c.a;
    else if (s == 4) m = k_luma(c.rgb); else if (s == 5) m = h.x; else if (s == 6) m = (max(c.r, max(c.g, c.b)) + min(c.r, min(c.g, c.b))) / 2;
    else if (s == 7) m = h.y; else if (s == 8) m = 1; else m = 0;
    if (inv > 0.5) m = 1 - m;
    return k_pre(float4(c.rgb, m * (c.a > 0 ? 1 : 0)));
}
//@@@@
// @name Solid Composite
// @kind effect
// @category Channel
// @param srcop "Source Opacity" float 0 100 100
// @param col "Color" color #2050C0
// @param op "Opacity" float 0 100 100
// @param mode "Blending Mode" choice 0 Normal|Add|Multiply|Screen|Overlay|Darken|Lighten|Difference
float4 effect(float2 uv) {
    // The solid is the background; the clip goes over it.
    float4 s = A(uv) * srcop / 100.0;
    float3 base = k_col(col);
    float4 bg = float4(base, 1) * op / 100.0;
    if (mode < 0.5) return s + bg * (1 - s.a);
    float4 r = k_blend(bg, k_un(s).rgb, s.a, mode);
    return r;
}
//@@@@
// @name Brightness & Contrast
// @kind effect
// @category Color Correction
// @param bright "Brightness" float -100 100 0
// @param contr "Contrast" float -100 100 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = c.rgb + bright / 200.0;
    float k = contr >= 0 ? 1.0 / max(1.0 - contr / 101.0, 0.01) : 1.0 + contr / 100.0;
    x = (x - 0.5) * k + 0.5;
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Change Color
// @kind effect
// @category Color Correction
// @param hue "Hue Transform" float -180 180 0
// @param light "Lightness Transform" float -100 100 0
// @param satt "Saturation Transform" float -100 100 0
// @param target "Color To Change" color #E03020
// @param tol "Matching Tolerance" float 0 100 15
// @param soft "Matching Softness" float 0 100 0
// @param match "Match Colors" choice 1 Using RGB|Using Hue|Using Chroma
// @param inv "Invert Color Correction Mask" bool 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 t = k_col(target);
    float d;
    if (match < 0.5) d = length(c.rgb - t) / 1.732;
    else if (match < 1.5) { float dh = abs(k_rgb2hsv(c.rgb).x - k_rgb2hsv(t).x); d = min(dh, 1 - dh) * 2; }
    else { float3 a = c.rgb - k_luma(c.rgb), b = t - k_luma(t); d = length(a - b); }
    float m = 1.0 - saturate((d - tol / 100.0) / max(soft / 100.0, 0.001));
    if (inv > 0.5) m = 1 - m;
    float3 h = k_rgb2hsv(c.rgb);
    h.x = frac(h.x + hue / 360.0 + 1.0);
    h.y = saturate(h.y * (1.0 + satt / 100.0));
    h.z = saturate(h.z + light / 100.0);
    return k_pre(float4(lerp(c.rgb, k_hsv2rgb(h), m), c.a));
}
//@@@@
// @name Change to Color
// @kind effect
// @category Color Correction
// @param from "From" color #E03020
// @param to "To" color #20A040
// @param change "Change" choice 0 Hue|Hue & Lightness|Hue Lightness & Saturation|Hue & Saturation
// @param tol "Tolerance" float 0 100 10
// @param soft "Softness" float 0 100 20
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 h = k_rgb2hsv(c.rgb), f = k_rgb2hsv(k_col(from)), t = k_rgb2hsv(k_col(to));
    float dh = abs(h.x - f.x); dh = min(dh, 1 - dh) * 2;
    float m = (1.0 - saturate((dh - tol / 100.0) / max(soft / 100.0, 0.001))) * saturate(h.y * 4.0);
    float3 o = h;
    o.x = frac(h.x + (t.x - f.x) + 1.0);
    int k = (int)(change + 0.5);
    if (k == 1 || k == 2) o.z = saturate(h.z + (t.z - f.z));
    if (k == 2 || k == 3) o.y = saturate(h.y + (t.y - f.y));
    return k_pre(float4(lerp(c.rgb, k_hsv2rgb(o), m), c.a));
}
//@@@@
// @name Color Balance
// @kind effect
// @category Color Correction
// @param sr "Shadow Red Balance" float -100 100 0
// @param sg "Shadow Green Balance" float -100 100 0
// @param sb "Shadow Blue Balance" float -100 100 0
// @param mr "Midtone Red Balance" float -100 100 0
// @param mg "Midtone Green Balance" float -100 100 0
// @param mb "Midtone Blue Balance" float -100 100 0
// @param hr "Highlight Red Balance" float -100 100 0
// @param hg "Highlight Green Balance" float -100 100 0
// @param hb "Highlight Blue Balance" float -100 100 0
// @param keep "Preserve Luminosity" bool 1
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float l = k_luma(c.rgb);
    float ws = saturate(1.0 - l * 3.0), wh = saturate(l * 3.0 - 2.0), wm = 1.0 - ws - wh;
    float3 o = c.rgb + (float3(sr, sg, sb) * ws + float3(mr, mg, mb) * wm + float3(hr, hg, hb) * wh) / 250.0;
    if (keep > 0.5) o += l - k_luma(o);
    return k_pre(float4(saturate(o), c.a));
}
//@@@@
// @name Color Balance (HLS)
// @kind effect
// @category Color Correction
// @param hue "Hue" float -180 180 0
// @param light "Lightness" float -100 100 0
// @param sat "Saturation" float -100 100 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = k_hue_rotate(c.rgb, hue);
    x = light >= 0 ? lerp(x, 1, light / 100.0) : x * (1 + light / 100.0);
    x = k_sat(x, 1 + sat / 100.0);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Leave Color
// @kind effect
// @category Color Correction
// @param amount "Amount to Decolor" float 0 100 100
// @param keepc "Color to Leave" color #D03020
// @param tol "Tolerance" float 0 100 20
// @param soft "Edge Softness" float 0 100 10
// @param match "Match Colors" choice 1 Using RGB|Using Hue
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 t = k_col(keepc);
    float d;
    if (match < 0.5) d = length(c.rgb - t) / 1.732;
    else { float dh = abs(k_rgb2hsv(c.rgb).x - k_rgb2hsv(t).x); d = min(dh, 1 - dh) * 2 + (1 - saturate(k_rgb2hsv(c.rgb).y * 3)); }
    float keep = 1.0 - saturate((d - tol / 100.0) / max(soft / 100.0, 0.001));
    float g = k_luma(c.rgb);
    float3 o = lerp(c.rgb, float3(g, g, g), (1 - keep) * amount / 100.0);
    return k_pre(float4(o, c.a));
}
//@@@@
// @name Tint
// @kind effect
// @category Color Correction
// @param black "Map Black To" color #000000
// @param white "Map White To" color #F0D090
// @param amount "Amount to Tint" float 0 100 100
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 t = lerp(k_col(black), k_col(white), k_luma(c.rgb));
    return k_pre(float4(lerp(c.rgb, t, amount / 100.0), c.a));
}
//@@@@
// @name Broadcast Colors
// @kind effect
// @category Color Correction
// @param how "How To Make Color Safe" choice 0 Reduce Luminance|Reduce Saturation|Key Out Unsafe|Key Out Safe
// @param ire "Maximum Signal Amplitude (IRE)" float 90 120 100
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    // 100 IRE = legal video white (235 of 255).
    float lim = ire / 100.0 * 0.922;
    float l = k_luma(c.rgb);
    float peak = max(c.r, max(c.g, c.b));
    bool unsafe = peak > lim;
    float3 o = c.rgb;
    if (how < 0.5) o = unsafe ? c.rgb * lim / peak : c.rgb;
    else if (how < 1.5) o = unsafe ? lerp(float3(l, l, l), c.rgb, saturate((lim - l) / max(peak - l, 1e-4))) : c.rgb;
    else if (how < 2.5) return unsafe ? 0 : A(uv);
    else return unsafe ? A(uv) : 0;
    return k_pre(float4(o, c.a));
}
//@@@@
// @name Video Limiter
// @kind effect
// @category Color Correction
// @param lmin "Luma Min (%)" float -10 50 0
// @param lmax "Luma Max (%)" float 50 110 100
// @param cmax "Chroma Max (%)" float 0 150 100
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float l = k_luma(c.rgb);
    float3 ch = c.rgb - l;
    float cm = length(ch);
    if (cm > cmax / 100.0 * 0.6) ch *= cmax / 100.0 * 0.6 / cm;
    float nl = clamp(l, lmin / 100.0, lmax / 100.0);
    return k_pre(float4(saturate(nl + ch), c.a));
}
//@@@@
// @name Three-Way Color Corrector
// @kind effect
// @category Color Correction
// @param sh "Shadows Hue" float -180 180 200
// @param sa "Shadows Balance" float 0 100 0
// @param mh "Midtones Hue" float -180 180 0
// @param ma "Midtones Balance" float 0 100 0
// @param hh "Highlights Hue" float -180 180 40
// @param ha "Highlights Balance" float 0 100 0
// @param inb "Input Black Level" float 0 200 0
// @param ing "Input Gray Level" float 0.1 10 1
// @param inw "Input White Level" float 55 255 255
// @param sat "Master Saturation" float 0 200 100
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = saturate((c.rgb * 255 - inb) / max(inw - inb, 1));
    x = pow(x, 1.0 / ing);
    float l = k_luma(x);
    float ws = saturate(1 - l * 2.5), wh = saturate(l * 2.5 - 1.5), wm = saturate(1 - ws - wh);
    float3 cs = k_hsv2rgb(float3(frac(sh / 360 + 1), 1, 1)) - 0.5;
    float3 cmid = k_hsv2rgb(float3(frac(mh / 360 + 1), 1, 1)) - 0.5;
    float3 chi = k_hsv2rgb(float3(frac(hh / 360 + 1), 1, 1)) - 0.5;
    x += (cs * sa * ws + cmid * ma * wm + chi * ha * wh) / 150.0;
    x = k_sat(x, sat / 100.0);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Fast Color Corrector
// @kind effect
// @category Color Correction
// @param hue "Hue Angle" float -180 180 0
// @param mag "Balance Magnitude" float 0 100 0
// @param ang "Balance Angle" float -180 180 0
// @param sat "Saturation" float 0 200 100
// @param inb "Input Black Level" float 0 200 0
// @param ing "Input Gray Level" float 0.1 10 1
// @param inw "Input White Level" float 55 255 255
// @param outb "Output Black Level" float 0 200 0
// @param outw "Output White Level" float 55 255 255
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = saturate((c.rgb * 255 - inb) / max(inw - inb, 1));
    x = pow(x, 1.0 / ing);
    x = (outb + x * (outw - outb)) / 255;
    x = k_hue_rotate(saturate(x), hue);
    x += (k_hsv2rgb(float3(frac(ang / 360 + 1), 1, 1)) - 0.5) * mag / 120.0;
    x = k_sat(x, sat / 100.0);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name ASC CDL
// @kind effect
// @category Color Correction
// @param slr "Red Slope" float 0 4 1
// @param slg "Green Slope" float 0 4 1
// @param slb "Blue Slope" float 0 4 1
// @param ofr "Red Offset" float -1 1 0
// @param ofg "Green Offset" float -1 1 0
// @param ofb "Blue Offset" float -1 1 0
// @param pwr "Red Power" float 0.1 4 1
// @param pwg "Green Power" float 0.1 4 1
// @param pwb "Blue Power" float 0.1 4 1
// @param sat "Saturation" float 0 4 1
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = pow(saturate(c.rgb * float3(slr, slg, slb) + float3(ofr, ofg, ofb)), float3(pwr, pwg, pwb));
    x = k_sat(x, sat);
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Color Grade
// @kind effect
// @category Color Correction
// @param temp "Temperature" float -100 100 0
// @param tint "Tint" float -100 100 0
// @param expo "Exposure" float -4 4 0
// @param contr "Contrast" float -100 100 0
// @param high "Highlights" float -100 100 0
// @param shad "Shadows" float -100 100 0
// @param whites "Whites" float -100 100 0
// @param blacks "Blacks" float -100 100 0
// @param sat "Saturation" float 0 200 100
// @param vib "Vibrance" float -100 100 0
// @param fade "Faded Film" float 0 100 0
// @param vig "Vignette Amount" float -3 3 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 x = c.rgb;
    // White balance: warmer / cooler and green / magenta.
    x *= float3(1 + temp / 300.0, 1 - tint / 300.0, 1 - temp / 300.0);
    x *= exp2(expo);
    float l = k_luma(x);
    x += (whites / 300.0) * saturate(l * 2 - 1) + (blacks / 300.0) * saturate(1 - l * 2);
    x += (high / 250.0) * smoothstep(0.4, 1.0, l) + (shad / 250.0) * (1 - smoothstep(0.0, 0.6, l));
    x = (x - 0.5) * (1 + contr / 100.0) + 0.5;
    x = saturate(x);
    float s = max(x.r, max(x.g, x.b)) - min(x.r, min(x.g, x.b));
    x = k_sat(x, sat / 100.0 * (1 + vib / 100.0 * (1 - s)));
    x = lerp(x, 0.1 + x * 0.8, fade / 100.0);
    float2 d = uv - 0.5;
    float v = saturate(1 - dot(d, d) * 2.2);
    x *= vig < 0 ? lerp(1, v, -vig / 3) : 1;
    x = vig > 0 ? lerp(x, 1, (1 - v) * vig / 3) : x;
    return k_pre(float4(saturate(x), c.a));
}
//@@@@
// @name Color Balance (RGB)
// @kind effect
// @category Image Control
// @param red "Red" float 0 200 100
// @param green "Green" float 0 200 100
// @param blue "Blue" float 0 200 100
float4 effect(float2 uv) {
    float4 c = A(uv);
    return float4(saturate(c.rgb * float3(red, green, blue) / 100.0 / max(c.a, 1e-5)) * c.a, c.a);
}
//@@@@
// @name Color Pass
// @kind effect
// @category Image Control
// @param keepc "Color" color #D03020
// @param sim "Similarity" float 0 100 20
// @param rev "Reverse" bool 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float d = length(c.rgb - k_col(keepc)) / 1.732;
    float keep = d < sim / 100.0 ? 1.0 : 0.0;
    if (rev > 0.5) keep = 1 - keep;
    float g = k_luma(c.rgb);
    return k_pre(float4(lerp(float3(g, g, g), c.rgb, keep), c.a));
}
//@@@@
// @name Color Replace
// @kind effect
// @category Image Control
// @param target "Target Color" color #D03020
// @param repl "Replace Color" color #2060E0
// @param sim "Similarity" float 0 100 20
// @param solid "Solid Colors" bool 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 t = k_col(target), r = k_col(repl);
    float d = length(c.rgb - t) / 1.732;
    if (d >= sim / 100.0) return A(uv);
    float3 o = solid > 0.5 ? r : saturate(r + (c.rgb - t));
    return k_pre(float4(o, c.a));
}
//@@@@
// @name Gamma Correction
// @kind effect
// @category Image Control
// @param gamma "Gamma" float 1 28 10
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    return k_pre(float4(pow(saturate(c.rgb), gamma / 10.0), c.a));
}
