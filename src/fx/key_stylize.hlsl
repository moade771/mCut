// @name Color Key
// @kind effect
// @category Keying
// @param keyc "Key Color" color #00B140
// @param tol "Color Tolerance" float 0 255 60
// @param thin "Edge Thin" float -5 5 0
// @param feather "Edge Feather" float 0 10 1
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float d = length(c.rgb - k_col(keyc)) * 255.0 / 1.732;
    float f = max(feather * 6.0, 0.5);
    float m = saturate((d - tol + thin * 6.0) / f + 0.5);
    return A(uv) * m;
}
//@@@@
// @name Luma Key
// @kind effect
// @category Keying
// @param thresh "Threshold" float 0 100 20
// @param cutoff "Cutoff" float 0 100 5
float4 effect(float2 uv) {
    float l = k_luma(k_un(A(uv)).rgb) * 100.0;
    // Dark areas (below the threshold) become transparent, softly from the cutoff up.
    float m = saturate((l - cutoff) / max(thresh - cutoff, 0.5));
    return A(uv) * m;
}
//@@@@
// @name Advanced Key
// @kind effect
// @category Keying
// @param keyc "Key Color" color #00B140
// @param output "Output" choice 0 Composite|Alpha Channel|Color Channel
// @param transp "Transparency" float 0 100 45
// @param highlight "Highlight" float 0 100 10
// @param shadow "Shadow" float 0 100 50
// @param tol "Tolerance" float 0 100 50
// @param pedestal "Pedestal" float 0 100 10
// @param choke "Choke" float 0 100 0
// @param soften "Soften" float 0 100 0
// @param contr "Contrast" float 0 100 0
// @param spill "Spill Suppression" float 0 100 50
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 k = k_col(keyc);
    // How much this pixel is the key colour: its chroma along the key's chroma.
    float3 cc = c.rgb - k_luma(c.rgb), kc = k - k_luma(k);
    float kl = max(length(kc), 1e-3);
    float along = dot(cc, kc) / (kl * kl);
    float off = length(cc - kc * along) / kl;
    float keyness = saturate(along - off * (1.0 - tol / 100.0) * 2.0);
    float l = k_luma(c.rgb);
    keyness *= saturate(1.0 - (l - 0.85) * highlight / 10.0) * saturate(1.0 - (0.15 - l) * shadow / 10.0);
    float m = 1.0 - saturate((keyness - pedestal / 200.0) / max(1.0 - transp / 100.0, 0.02));
    m = saturate((m - 0.5) * (1.0 + contr / 20.0) + 0.5);
    m = saturate(m - choke / 200.0);
    // Spill: pull the key colour out of what's left.
    float3 col = c.rgb;
    float s = saturate(dot(cc, kc) / (kl * kl)) * spill / 100.0;
    col -= kc * s;
    col = saturate(col);
    if (output > 1.5) return float4(col, 1);
    if (output > 0.5) return float4(m, m, m, 1);
    return float4(col * c.a * m, c.a * m);
}
//@@@@
// @name Non Red Key
// @kind effect
// @category Keying
// @param thresh "Threshold" float 0 100 30
// @param cutoff "Cutoff" float 0 100 10
// @param defringe "Defringing" choice 0 None|Green|Blue
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float gb = max(c.g, c.b) - c.r;
    float m = 1.0 - saturate((gb * 100.0 - cutoff) / max(thresh - cutoff, 0.5));
    float3 col = c.rgb;
    if (defringe > 0.5 && defringe < 1.5) col.g = min(col.g, max(col.r, col.b));
    if (defringe > 1.5) col.b = min(col.b, max(col.r, col.g));
    return float4(col * c.a * m, c.a * m);
}
//@@@@
// @name Alpha Adjust
// @kind effect
// @category Keying
// @param op "Opacity" float 0 100 100
// @param ignore "Ignore Alpha" bool 0
// @param inv "Invert Alpha" bool 0
// @param maskonly "Mask Only" bool 0
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float a = ignore > 0.5 ? 1.0 : c.a;
    if (inv > 0.5) a = 1.0 - a;
    a *= op / 100.0;
    if (maskonly > 0.5) return float4(a, a, a, 1);
    return float4(c.rgb * a, a);
}
//@@@@
// @name RGB Difference Key
// @kind effect
// @category Keying
// @param keyc "Color" color #00B140
// @param sim "Similarity" float 0 100 20
// @param smooth "Smoothing" choice 1 None|Low|High
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float3 d = abs(c.rgb - k_col(keyc));
    float dm = max(d.r, max(d.g, d.b)) * 100.0;
    float s = smooth < 0.5 ? 0.5 : smooth < 1.5 ? 6.0 : 15.0;
    float m = saturate((dm - sim) / s + 0.5);
    return A(uv) * m;
}
//@@@@
// @name Median
// @kind effect
// @category Noise & Grain
// @param radius "Radius" float 0 10 2
float4 effect(float2 uv) {
    // The median of a 3x3 neighbourhood spaced by the radius (a min / max network).
    float r = max(radius * REF, 0.0);
    if (r < 0.5) return A(uv);
    float2 p = PX * r;
    float4 v0 = A(uv + float2(-p.x, -p.y)), v1 = A(uv + float2(0, -p.y)), v2 = A(uv + float2(p.x, -p.y));
    float4 v3 = A(uv + float2(-p.x, 0)), v4 = A(uv), v5 = A(uv + float2(p.x, 0));
    float4 v6 = A(uv + float2(-p.x, p.y)), v7 = A(uv + float2(0, p.y)), v8 = A(uv + float2(p.x, p.y));
    #define S2(a, b) { float4 t = min(a, b); b = max(a, b); a = t; }
    S2(v1, v2) S2(v4, v5) S2(v7, v8) S2(v0, v1) S2(v3, v4) S2(v6, v7) S2(v1, v2) S2(v4, v5) S2(v7, v8)
    S2(v0, v3) S2(v5, v8) S2(v4, v7) S2(v3, v6) S2(v1, v4) S2(v2, v5) S2(v4, v7) S2(v4, v2) S2(v6, v4) S2(v4, v2)
    return v4;
}
//@@@@
// @name Dust & Scratches
// @kind effect
// @category Noise & Grain
// @param radius "Radius" float 1 10 2
// @param thresh "Threshold" float 0 255 30
float4 effect(float2 uv) {
    // Pixels far from their neighbourhood's median are replaced by it.
    float2 p = PX * max(radius * REF, 1.0);
    float4 v0 = A(uv + float2(-p.x, -p.y)), v1 = A(uv + float2(0, -p.y)), v2 = A(uv + float2(p.x, -p.y));
    float4 v3 = A(uv + float2(-p.x, 0)), v4 = A(uv), v5 = A(uv + float2(p.x, 0));
    float4 v6 = A(uv + float2(-p.x, p.y)), v7 = A(uv + float2(0, p.y)), v8 = A(uv + float2(p.x, p.y));
    float4 o = v4;
    #define S2(a, b) { float4 t = min(a, b); b = max(a, b); a = t; }
    S2(v1, v2) S2(v4, v5) S2(v7, v8) S2(v0, v1) S2(v3, v4) S2(v6, v7) S2(v1, v2) S2(v4, v5) S2(v7, v8)
    S2(v0, v3) S2(v5, v8) S2(v4, v7) S2(v3, v6) S2(v1, v4) S2(v2, v5) S2(v4, v7) S2(v4, v2) S2(v6, v4) S2(v4, v2)
    return abs(k_luma(o.rgb) - k_luma(v4.rgb)) * 255.0 > thresh ? v4 : o;
}
//@@@@
// @name Noise HLS
// @kind effect
// @category Noise & Grain
// @param ntype "Noise" choice 0 Uniform|Squared|Grain
// @param hue "Hue" float 0 100 0
// @param light "Lightness" float 0 100 20
// @param sat "Saturation" float 0 100 0
// @param grain "Grain Size" float 1 100 1
// @param phase "Noise Phase" float -3600 3600 0
// @param animate "Animate" bool 1
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float2 p = floor(uv * SIZE / max(grain * REF, 1.0));
    float t = phase / 37.0 + (animate > 0.5 ? floor(TIME * 24.0) : 0.0);
    float3 n = float3(k_hash(p + t), k_hash(p + t + 17.3), k_hash(p + t + 41.9)) * 2.0 - 1.0;
    if (ntype > 0.5 && ntype < 1.5) n = n * abs(n);
    if (ntype > 1.5) n = (n + float3(k_hash(p * 1.3 + t), k_hash(p * 1.7 + t), k_hash(p * 2.1 + t)) * 2.0 - 1.0) * 0.5;
    float3 h = k_rgb2hsv(c.rgb);
    h.x = frac(h.x + n.x * hue / 200.0 + 1.0);
    h.y = saturate(h.y + n.z * sat / 100.0);
    h.z = saturate(h.z + n.y * light / 100.0);
    return k_pre(float4(k_hsv2rgb(h), c.a));
}
//@@@@
// @name Noise Alpha
// @kind effect
// @category Noise & Grain
// @param ntype "Noise" choice 0 Uniform Random|Squared Random|Uniform Animation
// @param amount "Amount" float 0 100 30
// @param phase "Random Phase" float -3600 3600 0
float4 effect(float2 uv) {
    float4 c = A(uv);
    float t = phase / 37.0 + (ntype > 1.5 ? floor(TIME * 24.0) : 0.0);
    float n = k_hash(floor(uv * SIZE) + t);
    if (ntype > 0.5 && ntype < 1.5) n *= n;
    float m = lerp(1.0, n, amount / 100.0);
    return c * m;
}
//@@@@
// @name Basic 3D
// @kind effect
// @category Perspective
// @param swivel "Swivel" float -180 180 0
// @param tilt "Tilt" float -180 180 0
// @param dist "Distance to Image" float -100 100 0
// @param spec "Specular Highlight" bool 0
float4 effect(float2 uv) {
    // Ray from a camera in front of the frame onto the turned picture plane.
    float f = 2.0;
    float3 ro = float3(0, 0, -f);
    float3 rd = normalize(float3((uv - 0.5) * float2(SIZE.x / SIZE.y, 1.0), f));
    float sy = radians(swivel), tx = radians(tilt);
    float3 nrm = float3(sin(sy) * cos(tx), -sin(tx), -cos(sy) * cos(tx));
    float3 ax = float3(cos(sy), 0, sin(sy));
    float3 ay = cross(nrm, ax);
    float3 c = float3(0, 0, dist / 50.0);
    float den = dot(rd, nrm);
    if (abs(den) < 1e-5) return 0;
    float t = dot(c - ro, nrm) / den;
    if (t <= 0) return 0;
    float3 hit = ro + rd * t - c;
    float2 p = float2(dot(hit, ax), dot(hit, -ay));
    float2 src = p / float2(SIZE.x / SIZE.y, 1.0) + 0.5;
    float4 o = Ab(src);
    if (spec > 0.5) {
        float s = pow(saturate(dot(reflect(rd, nrm), normalize(float3(0.3, 0.4, -1.0)))), 40.0);
        o.rgb = min(o.rgb + s * o.a, o.a);
    }
    return o;
}
//@@@@
// @name Bevel Alpha
// @kind effect
// @category Perspective
// @param thick "Edge Thickness" float 0 50 5
// @param angle "Light Angle" float -180 180 -60
// @param lcol "Light Color" color #FFFFFF
// @param inten "Light Intensity" float 0 1 0.4
float4 effect(float2 uv) {
    float4 c = Ab(uv);
    float r = max(thick * REF, 0.5);
    float2 l = float2(cos(radians(angle)), sin(radians(angle)));
    // Slope of the alpha edge toward the light, from samples across the thickness.
    float hi = Ab(uv - l * PX * r).a, lo = Ab(uv + l * PX * r).a;
    float s = (lo - hi) * inten;
    float3 col = k_un(c).rgb;
    col = s > 0 ? lerp(col, k_col(lcol), s) : col * (1 + s);
    return float4(saturate(col) * c.a, c.a);
}
//@@@@
// @name Bevel Edges
// @kind effect
// @category Perspective
// @param thick "Edge Thickness (%)" float 0 50 5
// @param angle "Light Angle" float -180 180 -60
// @param lcol "Light Color" color #FFFFFF
// @param inten "Light Intensity" float 0 1 0.4
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float t = max(thick / 100.0, 1e-4);
    float2 d = min(uv, 1 - uv);
    float e = min(d.x, d.y);
    if (e >= t) return A(uv);
    float2 l = float2(cos(radians(angle)), sin(radians(angle)));
    // Which side's bevel this is: left/top lit, right/bottom shaded (relative to the light).
    float2 n = d.x < d.y ? float2(uv.x < 0.5 ? -1 : 1, 0) : float2(0, uv.y < 0.5 ? -1 : 1);
    float s = -dot(n, l) * inten;
    float3 col = s > 0 ? lerp(c.rgb, k_col(lcol), s) : c.rgb * (1 + s);
    return k_pre(float4(saturate(col), c.a));
}
//@@@@
// @name Radial Shadow
// @kind effect
// @category Perspective
// @param scol "Shadow Color" color #000000
// @param op "Opacity" float 0 100 50
// @param lx "Light Source X (%)" float -100 200 50
// @param ly "Light Source Y (%)" float -100 200 -20
// @param dist "Projection Distance" float 0 100 10
// @param soft "Softness" float 0 100 10
// @param only "Shadow Only" bool 0
float4 effect(float2 uv) {
    float2 l = float2(lx, ly) / 100.0;
    float k = 1.0 + dist / 50.0;
    // The shadow at this point comes from the picture nearer the light.
    float2 src = l + (uv - l) / k;
    float a = 0;
    float r = soft * REF;
    [loop] for (float i = 0; i < 12; i += 1) {
        float ang = i * 0.5236;
        a += Ab(src + float2(cos(ang), sin(ang)) * PX * r * frac(i * 0.618 + 0.3)).a;
    }
    a = a / 12.0 * op / 100.0;
    float4 sh = float4(k_col(scol), 1) * a;
    if (only > 0.5) return sh;
    float4 c = A(uv);
    return c + sh * (1 - c.a);
}
//@@@@
// @name Alpha Glow
// @kind effect
// @category Stylize
// @param glow "Glow" float 0 100 10
// @param bright "Brightness" float 0 255 255
// @param startc "Start Color" color #FFFFFF
// @param endc "End Color" color #3080FF
// @param fade "Fade Out" bool 1
float4 effect(float2 uv) {
    float4 c = Ab(uv);
    float r = glow * REF;
    float a = 0, w = 0;
    [loop] for (float i = 0; i < 24; i += 1) {
        float rr = sqrt((i + 0.5) / 24.0) * r;
        float ang = i * 2.39996;
        float wi = fade > 0.5 ? 1.0 - (i + 0.5) / 24.0 : 1.0;
        a += Ab(uv + float2(cos(ang), sin(ang)) * rr * PX).a * wi;
        w += wi;
    }
    a = saturate(a / max(w, 1e-4) * 2.0) * bright / 255.0;
    float3 gcol = lerp(k_col(endc), k_col(startc), a);
    float ga = a * (1 - c.a);
    return c + float4(gcol * ga, ga);
}
//@@@@
// @name Brush Strokes
// @kind effect
// @category Stylize
// @param angle "Stroke Angle" float -180 180 135
// @param bsize "Brush Size" float 1 10 2
// @param slen "Stroke Length" float 0 32 8
// @param density "Stroke Density" float 0 2 1
// @param rnd "Stroke Randomness" float 0 2 1
// @param surface "Paint Surface" choice 0 Paint On Original Image|Paint On Transparent|Paint On White|Paint On Black
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float2 cell = floor(uv * SIZE / (bsize * 3.0 * REF));
    float jit = (k_hash(cell) - 0.5) * rnd * 40.0;
    float2 dir = float2(cos(radians(angle + jit)), sin(radians(angle + jit))) * PX;
    float4 acc = 0;
    float n = 0;
    float len = slen * REF * (0.5 + k_hash(cell + 3.3) * density);
    [loop] for (float i = -8; i <= 8; i += 1) {
        acc += A(uv + dir * (i / 8.0) * len);
        n += 1;
    }
    float4 s = acc / n;
    float4 base = surface < 0.5 ? A(uv) : surface < 1.5 ? 0 : surface < 2.5 ? float4(1, 1, 1, 1) : float4(0, 0, 0, 1);
    float cover = saturate(density * 0.6 + k_hash(cell + 9.1) * 0.5);
    float4 o = lerp(base, s, cover);
    return lerp(o, A(uv), blend / 100.0);
}
//@@@@
// @name Color Emboss
// @kind effect
// @category Stylize
// @param direction "Direction" float -180 180 45
// @param relief "Relief" float 0 10 2
// @param contr "Contrast" float 0 400 100
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float2 d = float2(cos(radians(direction)), -sin(radians(direction))) * PX * max(relief * REF, 0.5);
    float4 c = k_un(A(uv));
    float3 e = k_un(A(uv + d)).rgb - k_un(A(uv - d)).rgb;
    float3 o = saturate(0.5 + e * contr / 100.0);
    o = saturate(o + c.rgb - 0.5);
    return lerp(k_pre(float4(o, c.a)), A(uv), blend / 100.0);
}
//@@@@
// @name Emboss
// @kind effect
// @category Stylize
// @param direction "Direction" float -180 180 45
// @param relief "Relief" float 0 10 2
// @param contr "Contrast" float 0 400 100
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float2 d = float2(cos(radians(direction)), -sin(radians(direction))) * PX * max(relief * REF, 0.5);
    float4 c = A(uv);
    float e = k_luma(k_un(A(uv + d)).rgb) - k_luma(k_un(A(uv - d)).rgb);
    float g = saturate(0.5 + e * contr / 100.0);
    return lerp(float4(g, g, g, 1) * c.a, c, blend / 100.0);
}
//@@@@
// @name Find Edges
// @kind effect
// @category Stylize
// @param inv "Invert" bool 0
// @param blend "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float2 p = PX * max(REF, 1.0);
    float3 gx = k_un(A(uv + float2(p.x, 0))).rgb - k_un(A(uv - float2(p.x, 0))).rgb;
    float3 gy = k_un(A(uv + float2(0, p.y))).rgb - k_un(A(uv - float2(0, p.y))).rgb;
    float3 e = saturate(sqrt(gx * gx + gy * gy) * 2.0);
    float3 o = inv > 0.5 ? e : 1.0 - e;
    float4 c = A(uv);
    return lerp(float4(o * c.a, c.a), c, blend / 100.0);
}
//@@@@
// @name Posterize
// @kind effect
// @category Stylize
// @param level "Level" float 2 64 6
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float n = max(floor(level), 2.0) - 1.0;
    return k_pre(float4(floor(c.rgb * n + 0.5) / n, c.a));
}
//@@@@
// @name Replicate
// @kind effect
// @category Stylize
// @param count "Count" float 2 16 2
float4 effect(float2 uv) {
    return A(frac(uv * floor(count)));
}
//@@@@
// @name Roughen Edges
// @kind effect
// @category Stylize
// @param etype "Edge Type" choice 0 Roughen|Rusty|Cut
// @param border "Border" float 0 200 20
// @param sharp "Edge Sharpness" float 0 10 1
// @param scale "Scale" float 10 400 100
// @param cplx "Complexity" float 1 8 3
// @param evo "Evolution" float -3600 3600 0
float4 effect(float2 uv) {
    float2 d = min(uv, 1 - uv) * SIZE / REF;
    float e = min(d.x, d.y);
    float n = k_fbm(uv * SIZE / REF / scale + evo / 360.0, cplx);
    float t = e / max(border, 0.5) - (n - 0.5) * 1.6;
    float m = saturate((t - 0.4) * (1.0 + sharp * 4.0) + 0.5);
    if (etype > 1.5) m = t > 0.4 ? 1 : 0;
    float4 c = A(uv);
    if (etype > 0.5 && etype < 1.5) {
        float rust = saturate((0.8 - t) * 2.0);
        c.rgb = lerp(c.rgb, float3(0.45, 0.25, 0.1) * c.a, rust);
    }
    return c * m;
}
//@@@@
// @name Solarize
// @kind effect
// @category Stylize
// @param thresh "Threshold" float 0 100 50
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float t = thresh / 100.0;
    float3 o = c.rgb > t ? 1.0 - c.rgb : c.rgb;
    return k_pre(float4(o, c.a));
}
//@@@@
// @name Strobe Light
// @kind effect
// @category Stylize
// @param scol "Strobe Color" color #FFFFFF
// @param blend "Blend With Original" float 0 100 0
// @param dur "Strobe Duration (secs)" float 0.01 5 0.1
// @param period "Strobe Period (secs)" float 0.02 10 1
// @param prob "Random Strobe Probability" float 0 100 0
// @param stype "Strobe" choice 0 Operates On Color Only|Makes Layer Transparent
float4 effect(float2 uv) {
    float cyc = floor(TIME / period);
    bool on = frac(TIME / period) * period < dur;
    // With a probability, each flash happens only by chance.
    if (prob > 0.0 && k_hash(float2(cyc, 7.7)) * 100.0 >= prob) on = false;
    float4 c = A(uv);
    if (!on) return c;
    if (stype > 0.5) return c * blend / 100.0;
    return lerp(float4(k_col(scol), 1) * c.a, c, blend / 100.0);
}
//@@@@
// @name Threshold
// @kind effect
// @category Stylize
// @param level "Level" float 0 255 128
float4 effect(float2 uv) {
    float4 c = k_un(A(uv));
    float v = k_luma(c.rgb) * 255.0 >= level ? 1.0 : 0.0;
    return float4(v, v, v, 1) * c.a;
}
//@@@@
// @name Edge Feather
// @kind effect
// @category Transform
// @param amount "Amount" float 0 100 20
float4 effect(float2 uv) {
    float2 d = min(uv, 1 - uv) * SIZE / REF;
    float e = min(d.x, d.y);
    float m = saturate(e / max(amount * 2.0, 0.5));
    return A(uv) * (m * m * (3 - 2 * m));
}
//@@@@
// @name Block Dissolve
// @kind effect
// @category Transition
// @param done "Transition Completion" float 0 100 0
// @param bw "Block Width" float 1 200 10
// @param bh "Block Height" float 1 200 10
// @param feather "Feather" float 0 50 0
// @param softe "Soft Edges" bool 1
float4 effect(float2 uv) {
    float2 cell = floor(uv * SIZE / (float2(bw, bh) * REF));
    float n = k_hash(cell);
    float f = max(feather / 100.0, softe > 0.5 ? 0.02 : 0.0) + 1e-4;
    float m = saturate((n - done / 100.0) / f);
    return A(uv) * m;
}
//@@@@
// @name Gradient Wipe (Effect)
// @kind effect
// @category Transition
// @param done "Transition Completion" float 0 100 0
// @param soft "Transition Softness" float 0 100 10
// @param inv "Invert Gradient" bool 0
float4 effect(float2 uv) {
    // The clip's own brightness is the gradient: dark parts go first.
    float l = k_luma(k_un(A(uv)).rgb);
    if (inv > 0.5) l = 1 - l;
    float s = soft / 100.0 + 1e-3;
    float t = done / 100.0 * (1 + s);
    float m = saturate((l - t + s) / s);
    return A(uv) * m;
}
//@@@@
// @name Linear Wipe
// @kind effect
// @category Transition
// @param done "Transition Completion" float 0 100 0
// @param angle "Wipe Angle" float -360 360 90
// @param feather "Feather" float 0 500 0
float4 effect(float2 uv) {
    float2 dir = float2(sin(radians(angle)), -cos(radians(angle)));
    float2 p = (uv - 0.5) * SIZE;
    float ext = (abs(dir.x) * SIZE.x + abs(dir.y) * SIZE.y) * 0.5;
    float f = feather * REF + 0.5;
    float pos = dot(p, dir) / ext;          // -1 .. 1 across the frame
    float edge = lerp(-1.0 - f / ext, 1.0 + f / ext, done / 100.0);
    float m = saturate((pos - edge) * ext / f + 0.5);
    return A(uv) * m;
}
//@@@@
// @name Radial Wipe (Effect)
// @kind effect
// @category Transition
// @param done "Transition Completion" float 0 100 0
// @param start "Start Angle" float -360 360 0
// @param cx "Wipe Center X (%)" float 0 100 50
// @param cy "Wipe Center Y (%)" float 0 100 50
// @param wipe "Wipe" choice 0 Clockwise|Counterclockwise|Both
// @param feather "Feather" float 0 100 0
float4 effect(float2 uv) {
    float2 d = k_asp(uv) - k_asp(float2(cx, cy) / 100.0);
    float a = frac((degrees(atan2(d.x, -d.y)) - start) / 360.0 + 2.0);
    if (wipe > 0.5 && wipe < 1.5) a = 1.0 - a;
    if (wipe > 1.5) a = min(a, 1.0 - a) * 2.0;
    float f = feather / 360.0 + 1e-3;
    float m = saturate((a - done / 100.0) / f);
    return A(uv) * m;
}
//@@@@
// @name Venetian Blinds (Effect)
// @kind effect
// @category Transition
// @param done "Transition Completion" float 0 100 0
// @param direction "Direction" float -360 360 0
// @param width "Width" float 1 500 30
// @param feather "Feather" float 0 100 0
float4 effect(float2 uv) {
    float2 dir = float2(cos(radians(direction)), sin(radians(direction)));
    float p = dot(uv * SIZE, dir) / (width * REF);
    float f = frac(p);
    float fe = feather / 100.0 + 1e-3;
    float m = saturate((f - done / 100.0) / fe);
    return A(uv) * m;
}
