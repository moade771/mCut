// @name Additive Dissolve
// @kind transition
// @category Dissolve
float4 transition(float2 uv) {
    // Both pictures are added up, so the middle gets brighter.
    float p = PROGRESS;
    float4 a = A(uv) * saturate(2.0 - p * 2.0), b = B(uv) * saturate(p * 2.0);
    float4 o = a + b;
    o.a = max(a.a, b.a);
    o.rgb = min(o.rgb, o.a);
    return o;
}
//@@@@
// @name Film Dissolve
// @kind transition
// @category Dissolve
float4 transition(float2 uv) {
    // Mixed in linear light, like film: smoother than a plain cross dissolve.
    float4 a = A(uv), b = B(uv);
    float3 la = pow(saturate(a.rgb), 2.2), lb = pow(saturate(b.rgb), 2.2);
    float3 m = pow(lerp(la, lb, PROGRESS), 1.0 / 2.2);
    return float4(m, lerp(a.a, b.a, PROGRESS));
}
//@@@@
// @name Non-Additive Dissolve
// @kind transition
// @category Dissolve
float4 transition(float2 uv) {
    // The brighter picture wins, pixel by pixel.
    float p = PROGRESS;
    float4 a = A(uv) * saturate(2.0 - p * 2.0), b = B(uv) * saturate(p * 2.0);
    return k_luma(a.rgb) > k_luma(b.rgb) ? a : b;
}
//@@@@
// @name Iris Box
// @kind transition
// @category Iris
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param soft "Border Softness" float 0 100 2
float4 transition(float2 uv) {
    float2 d = abs(uv - float2(cx, cy) / 100.0);
    // Reaches the farthest corner at the end, from any centre.
    float2 far = max(float2(cx, cy) / 100.0, 1.0 - float2(cx, cy) / 100.0);
    float r = max(d.x / far.x, d.y / far.y);
    float s = soft / 100.0 + 1e-3;
    float m = saturate((PROGRESS * (1.0 + s) - r) / s);
    return lerp(A(uv), B(uv), m);
}
//@@@@
// @name Iris Cross
// @kind transition
// @category Iris
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param soft "Border Softness" float 0 100 2
float4 transition(float2 uv) {
    float2 d = abs(uv - float2(cx, cy) / 100.0);
    float r = min(d.x, d.y) * 2.0 + max(d.x, d.y) * 0.25;
    float s = soft / 100.0 + 1e-3;
    float m = saturate((PROGRESS * (1.0 + s) - r) / s);
    return lerp(A(uv), B(uv), m);
}
//@@@@
// @name Iris Diamond
// @kind transition
// @category Iris
// @param cx "Center X (%)" float 0 100 50
// @param cy "Center Y (%)" float 0 100 50
// @param soft "Border Softness" float 0 100 2
float4 transition(float2 uv) {
    float2 d = abs(uv - float2(cx, cy) / 100.0);
    float r = (d.x + d.y) / 1.0;
    float s = soft / 100.0 + 1e-3;
    float m = saturate((PROGRESS * (1.0 + s) - r) / s);
    return lerp(A(uv), B(uv), m);
}
//@@@@
// @name Band Slide
// @kind transition
// @category Slide
// @param bands "Bands" float 2 32 7
// @param vert "Vertical" bool 0
float4 transition(float2 uv) {
    // Bands of the new clip slide in from alternate sides.
    float n = floor(bands);
    float band = floor((vert > 0.5 ? uv.x : uv.y) * n);
    float side = fmod(band, 2.0) < 0.5 ? 1.0 : -1.0;
    float2 off = vert > 0.5 ? float2(0, side * (1.0 - PROGRESS)) : float2(side * (1.0 - PROGRESS), 0);
    float2 p = uv + off;
    return inside(p) ? B(p) : A(uv);
}
//@@@@
// @name Center Split
// @kind transition
// @category Slide
float4 transition(float2 uv) {
    // The old clip splits into four corners that slide away.
    float p = PROGRESS * 0.5;
    float2 q = uv;
    q.x += uv.x < 0.5 ? p : -p;
    q.y += uv.y < 0.5 ? p : -p;
    bool still = (uv.x < 0.5 ? q.x < 0.5 : q.x > 0.5) && (uv.y < 0.5 ? q.y < 0.5 : q.y > 0.5);
    return still ? A(q) : B(uv);
}
//@@@@
// @name Split
// @kind transition
// @category Slide
// @param vert "Vertical" bool 0
float4 transition(float2 uv) {
    // The old clip opens like two doors sliding apart.
    float p = PROGRESS * 0.5;
    float c = vert > 0.5 ? uv.y : uv.x;
    float q = c < 0.5 ? c + p : c - p;
    bool still = c < 0.5 ? q < 0.5 : q > 0.5;
    float2 s = vert > 0.5 ? float2(uv.x, q) : float2(q, uv.y);
    return still ? A(s) : B(uv);
}
//@@@@
// @name Band Wipe
// @kind transition
// @category Wipe
// @param bands "Bands" float 2 32 7
// @param angle "Angle" float -180 180 0
float4 transition(float2 uv) {
    float2 d = float2(cos(radians(angle)), sin(radians(angle)));
    float2 n = float2(-d.y, d.x);
    float2 c = uv - 0.5;
    float band = floor((dot(c, n) + 0.75) * floor(bands));
    float x = dot(c, d) / 1.414 + 0.5;
    if (fmod(band, 2.0) > 0.5) x = 1.0 - x;
    return x < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Barn Doors
// @kind transition
// @category Wipe
// @param vert "Vertical" bool 0
// @param soft "Border Softness" float 0 100 2
float4 transition(float2 uv) {
    float d = abs((vert > 0.5 ? uv.y : uv.x) - 0.5) * 2.0;
    float s = soft / 100.0 + 1e-3;
    float m = saturate((PROGRESS * (1.0 + s) - d) / s);
    return lerp(A(uv), B(uv), m);
}
//@@@@
// @name Checker Wipe
// @kind transition
// @category Wipe
// @param cols "Squares Across" float 2 32 8
float4 transition(float2 uv) {
    float2 cell = floor(uv * float2(floor(cols), floor(cols) * SIZE.y / SIZE.x));
    float2 f = frac(uv * float2(floor(cols), floor(cols) * SIZE.y / SIZE.x));
    float odd = fmod(cell.x + cell.y, 2.0);
    // Alternate squares wipe in, then the others.
    float t = saturate(PROGRESS * 2.0 - odd);
    return f.x < t ? B(uv) : A(uv);
}
//@@@@
// @name CheckerBoard
// @kind transition
// @category Wipe
// @param cols "Squares Across" float 2 32 8
float4 transition(float2 uv) {
    float2 g = float2(floor(cols), floor(cols) * SIZE.y / SIZE.x);
    float2 cell = floor(uv * g);
    float odd = fmod(cell.x + cell.y, 2.0);
    float t = saturate(PROGRESS * 2.0 - odd);
    return frac(uv.y * g.y) < t ? B(uv) : A(uv);
}
//@@@@
// @name Clock Wipe
// @kind transition
// @category Wipe
// @param soft "Border Softness" float 0 100 1
float4 transition(float2 uv) {
    float2 d = k_asp(uv) - k_asp(float2(0.5, 0.5));
    float a = frac(atan2(d.x, -d.y) / 6.2832 + 1.0);
    float s = soft / 100.0 + 1e-3;
    float m = saturate((PROGRESS * (1.0 + s) - a) / s);
    return lerp(A(uv), B(uv), m);
}
//@@@@
// @name Gradient Wipe
// @kind transition
// @category Wipe
// @param soft "Softness" float 0 100 10
// @param inv "Reverse" bool 0
float4 transition(float2 uv) {
    // The incoming clip's brightness decides the order: bright parts first.
    float l = k_luma(B(uv).rgb);
    if (inv > 0.5) l = 1.0 - l;
    float s = soft / 100.0 + 1e-3;
    float m = saturate((PROGRESS * (1.0 + s) - (1.0 - l)) / s);
    return lerp(A(uv), B(uv), m);
}
//@@@@
// @name Inset
// @kind transition
// @category Wipe
// @param corner "From Corner" choice 0 Top Left|Top Right|Bottom Left|Bottom Right
float4 transition(float2 uv) {
    float2 o = float2(corner > 0.5 && corner < 1.5 || corner > 2.5 ? 1 : 0, corner > 1.5 ? 1 : 0);
    float2 d = abs(uv - o);
    return max(d.x, d.y) < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Paint Splatter
// @kind transition
// @category Wipe
float4 transition(float2 uv) {
    // Blobs of the new clip spread until they cover everything.
    float2 q = k_asp(uv) * 6.0;
    float n = k_fbm(q, 4.0) * 0.7 + k_noise(q * 3.1) * 0.3;
    float m = saturate((PROGRESS * 1.3 - (1.0 - n)) / 0.06);
    return lerp(A(uv), B(uv), m);
}
//@@@@
// @name Pinwheel
// @kind transition
// @category Wipe
// @param blades "Blades" float 2 16 8
float4 transition(float2 uv) {
    float2 d = k_asp(uv) - k_asp(float2(0.5, 0.5));
    float a = frac(atan2(d.y, d.x) / 6.2832 * floor(blades) + 1.0);
    return a < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Radial Wipe
// @kind transition
// @category Wipe
// @param corner "From Corner" choice 0 Top Left|Top Right|Bottom Left|Bottom Right
float4 transition(float2 uv) {
    float2 o = float2(corner > 0.5 && corner < 1.5 || corner > 2.5 ? 1 : 0, corner > 1.5 ? 1 : 0);
    float2 d = abs(uv - o);
    float a = atan2(d.y, d.x) / 1.5708;
    return a < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Random Blocks
// @kind transition
// @category Wipe
// @param cols "Blocks Across" float 2 64 16
float4 transition(float2 uv) {
    float2 g = float2(floor(cols), floor(cols) * SIZE.y / SIZE.x);
    return k_hash(floor(uv * g) + 0.37) < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Random Wipe
// @kind transition
// @category Wipe
// @param cols "Blocks Across" float 2 64 24
float4 transition(float2 uv) {
    float2 g = float2(floor(cols), floor(cols) * SIZE.y / SIZE.x);
    float2 cell = floor(uv * g);
    // A ragged edge moving down, each block a little early or late.
    float t = (cell.y / g.y) * 0.75 + k_hash(cell) * 0.25;
    return t < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Spiral Boxes
// @kind transition
// @category Wipe
// @param cols "Boxes Across" float 2 20 8
float4 transition(float2 uv) {
    float n = floor(cols);
    float m = max(floor(n * SIZE.y / SIZE.x), 1.0);
    float2 cell = floor(uv * float2(n, m));
    // Which ring of the spiral this box is on, and where along that ring.
    float ring = min(min(cell.x, n - 1 - cell.x), min(cell.y, m - 1 - cell.y));
    float rings = ceil(min(n, m) / 2.0);
    float w = n - 2 * ring, h = m - 2 * ring;
    float2 lc = cell - ring;
    float per = max(2 * (w + h) - 4, 1);
    float pos;
    if (lc.y < 0.5) pos = lc.x;
    else if (lc.x > w - 1.5) pos = (w - 1) + lc.y;
    else if (lc.y > h - 1.5) pos = (w - 1) + (h - 1) + (w - 1 - lc.x);
    else pos = 2 * (w - 1) + (h - 1) + (h - 1 - lc.y);
    float t = (ring + pos / per) / rings;
    return t < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Venetian Blinds
// @kind transition
// @category Wipe
// @param slats "Slats" float 2 40 10
// @param vert "Vertical" bool 0
float4 transition(float2 uv) {
    float f = frac((vert > 0.5 ? uv.x : uv.y) * floor(slats));
    return f < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Wedge Wipe
// @kind transition
// @category Wipe
float4 transition(float2 uv) {
    float2 d = k_asp(uv) - k_asp(float2(0.5, 0.5));
    float a = abs(atan2(d.x, -d.y)) / 3.1416;
    return a < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Zig-Zag Blocks
// @kind transition
// @category Wipe
// @param cols "Blocks Across" float 2 32 10
float4 transition(float2 uv) {
    float n = floor(cols);
    float m = max(floor(n * SIZE.y / SIZE.x), 1.0);
    float2 cell = floor(uv * float2(n, m));
    float x = fmod(cell.y, 2.0) < 0.5 ? cell.x : n - 1 - cell.x;
    float t = (cell.y * n + x) / (n * m);
    return t < PROGRESS ? B(uv) : A(uv);
}
//@@@@
// @name Cube Spin
// @kind transition
// @category 3D Motion
// @param vert "Vertical" bool 0
float4 transition(float2 uv) {
    // Two faces of a cube turning by 90 degrees, seen in perspective.
    float p = PROGRESS;
    float2 q = vert > 0.5 ? uv.yx : uv;
    float edge = 1.0 - p;
    float4 o = 0;
    if (q.x < edge) {
        float u = q.x / max(edge, 1e-4);
        float sh = lerp(1.0, 0.8, p);
        float v = (q.y - 0.5) / lerp(sh, 1.0, u) + 0.5;
        float2 s = vert > 0.5 ? float2(v, u) : float2(u, v);
        if (v >= 0 && v <= 1) o = A(s) * lerp(1.0, 0.6, p);
    } else {
        float u = (q.x - edge) / max(p, 1e-4);
        float sh = lerp(0.8, 1.0, p);
        float v = (q.y - 0.5) / lerp(1.0, sh, u) + 0.5;
        float2 s = vert > 0.5 ? float2(v, u) : float2(u, v);
        if (v >= 0 && v <= 1) o = B(s) * lerp(0.6, 1.0, p);
    }
    return o;
}
//@@@@
// @name Flip Over
// @kind transition
// @category 3D Motion
// @param vert "Vertical" bool 0
float4 transition(float2 uv) {
    // A card flipping: the old clip on the front, the new one on the back.
    float a = PROGRESS * 3.1416;
    float w = abs(cos(a));
    float2 q = vert > 0.5 ? uv.yx : uv;
    float u = (q.x - 0.5) / max(w, 1e-3) + 0.5;
    float persp = 1.0 + sin(a) * 0.15 * (u - 0.5) * (PROGRESS < 0.5 ? 1 : -1);
    float v = (q.y - 0.5) * persp + 0.5;
    if (u < 0 || u > 1 || v < 0 || v > 1) return 0;
    float2 s = vert > 0.5 ? float2(v, u) : float2(u, v);
    return PROGRESS < 0.5 ? A(s) : B(s);
}
//@@@@
// @name Page Peel
// @kind transition
// @category Page Peel
float4 transition(float2 uv) {
    // The old clip curls away from the bottom-right corner.
    float2 dir = normalize(float2(1, 1));
    float pos = dot(uv, dir);
    float edge = lerp(1.5, -0.3, PROGRESS);
    float r = 0.08;
    if (pos > edge + r) return B(uv);
    if (pos < edge) {
        // Flat part, with the curl's shadow just before it.
        float sh = saturate((edge - pos) / 0.1);
        return lerp(A(uv), A(uv) * 0.75, (1 - sh) * 0.6);
    }
    // On the curl: the back of the page (a lighter, mirrored copy).
    float d = pos - edge;
    float2 back = uv - dir * (2.0 * d + r);
    float light = 0.6 + 0.4 * (1.0 - d / r);
    float4 bk = inside(back) ? A(back) : 0;
    return lerp(B(uv), float4(lerp(bk.rgb, bk.a, 0.5) * light, bk.a), bk.a);
}
//@@@@
// @name Page Turn
// @kind transition
// @category Page Peel
float4 transition(float2 uv) {
    // The page turns from right to left, showing its back as it goes.
    float edge = 1.0 - PROGRESS;
    if (uv.x > edge) {
        float back = edge - (uv.x - edge);
        if (back > 0 && back > edge - PROGRESS * 0.5) {
            float4 c = A(float2(back, uv.y));
            return float4(lerp(c.rgb, c.a, 0.6) * 0.9, c.a);
        }
        return B(uv);
    }
    float sh = saturate((edge - uv.x) / 0.08);
    return A(uv) * lerp(0.7, 1.0, sh);
}
