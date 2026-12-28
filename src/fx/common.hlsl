// Shared helpers for mCut's built-in effect library (prepended to each one).
// Every name here (functions, arguments and locals) starts with k so parameter names,
// which are #defines, can't clash with them.
float k_luma(float3 kc) { return dot(kc, float3(0.2126, 0.7152, 0.0722)); }
// A colour parameter: 0xRRGGBB packed in one number.
// (round, not +0.5: 0xFFFFFF + 0.5 isn't representable as a float and would become 0x1000000.)
float3 k_col(float kc) { uint ku = min((uint)round(kc), 0xFFFFFFu); return float3((ku >> 16) & 255, (ku >> 8) & 255, ku & 255) / 255.0; }
// Premultiplied <-> straight colour.
float4 k_un(float4 kc) { return kc.a > 1e-5 ? float4(kc.rgb / kc.a, kc.a) : float4(0, 0, 0, 0); }
float4 k_pre(float4 kc) { return float4(kc.rgb * kc.a, kc.a); }
float3 k_rgb2hsv(float3 kc) {
    float4 kK = float4(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    float4 kp = kc.g < kc.b ? float4(kc.bg, kK.wz) : float4(kc.gb, kK.xy);
    float4 kq = kc.r < kp.x ? float4(kp.xyw, kc.r) : float4(kc.r, kp.yzx);
    float kd = kq.x - min(kq.w, kq.y);
    return float3(abs(kq.z + (kq.w - kq.y) / (6.0 * kd + 1e-10)), kd / (kq.x + 1e-10), kq.x);
}
float3 k_hsv2rgb(float3 kc) {
    float3 kp = abs(frac(kc.xxx + float3(1.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0);
    return kc.z * lerp(float3(1, 1, 1), saturate(kp - 1.0), kc.y);
}
float3 k_hue_rotate(float3 kc, float kdeg) {
    float3 kh = k_rgb2hsv(kc);
    kh.x = frac(kh.x + kdeg / 360.0 + 1.0);
    return k_hsv2rgb(kh);
}
float3 k_sat(float3 kc, float ks) { float kl = k_luma(kc); return lerp(float3(kl, kl, kl), kc, ks); }
float k_hash(float2 kp) { return frac(sin(dot(kp, float2(127.1, 311.7))) * 43758.5453); }
float2 k_hash2(float2 kp) { return frac(sin(float2(dot(kp, float2(127.1, 311.7)), dot(kp, float2(269.5, 183.3)))) * 43758.5453); }
float k_noise(float2 kp) {
    float2 ki = floor(kp), kf = frac(kp);
    float2 ku = kf * kf * (3.0 - 2.0 * kf);
    return lerp(lerp(k_hash(ki), k_hash(ki + float2(1, 0)), ku.x), lerp(k_hash(ki + float2(0, 1)), k_hash(ki + float2(1, 1)), ku.x), ku.y);
}
float k_fbm(float2 kp, float koct) {
    float kv = 0.0, ka = 0.5;
    [loop] for (float ki = 0.0; ki < koct && ki < 8.0; ki += 1.0) { kv += ka * k_noise(kp); kp = kp * 2.03 + 17.1; ka *= 0.5; }
    return kv;
}
float2 k_rot(float2 kv, float kdeg) { float ks = sin(radians(kdeg)), kc = cos(radians(kdeg)); return float2(kv.x * kc - kv.y * ks, kv.x * ks + kv.y * kc); }
// Frame-aspect-corrected position (y in frame heights) for round shapes.
float2 k_asp(float2 kuv) { return float2(kuv.x * SIZE.x / SIZE.y, kuv.y); }
// Blend `ktop` (straight colour, opacity ka) over `kbase` (premultiplied) with a mode:
// 0 normal, 1 add, 2 multiply, 3 screen, 4 overlay, 5 darken, 6 lighten, 7 difference.
float4 k_blend(float4 kbase, float3 ktop, float ka, float kmode) {
    float4 kb = k_un(kbase);
    float3 kr = ktop;
    if (kmode > 0.5 && kmode < 1.5) kr = kb.rgb + ktop;
    else if (kmode > 1.5 && kmode < 2.5) kr = kb.rgb * ktop;
    else if (kmode > 2.5 && kmode < 3.5) kr = 1 - (1 - kb.rgb) * (1 - ktop);
    else if (kmode > 3.5 && kmode < 4.5) kr = kb.rgb < 0.5 ? 2 * kb.rgb * ktop : 1 - 2 * (1 - kb.rgb) * (1 - ktop);
    else if (kmode > 4.5 && kmode < 5.5) kr = min(kb.rgb, ktop);
    else if (kmode > 5.5 && kmode < 6.5) kr = max(kb.rgb, ktop);
    else if (kmode > 6.5) kr = abs(kb.rgb - ktop);
    float koa = max(kb.a, ka);
    float3 ko = kb.a > 1e-5 ? lerp(kb.rgb, saturate(kr), ka) : ktop;
    return float4(ko * koa, koa);
}
// Signed distance to a box of half-size kb at the origin.
float k_box(float2 kp, float2 kb) { float2 kd = abs(kp) - kb; return length(max(kd, 0)) + min(max(kd.x, kd.y), 0); }
