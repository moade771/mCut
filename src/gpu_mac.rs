//! GPU compositing on macOS via Metal (`MTLDevice`, `MTLCommandQueue`, `MTLTexture`).
//! Matches the D3D11 `Painter` interface so `render.rs`, `effects.rs`, and `back.rs` run
//! unchanged, including runtime compilation and hot-reloading of `.hlsl` effects translated
//! to Metal Shading Language.

use anyhow::{Context, Result, bail};
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::{Arc, Mutex, OnceLock};

use crate::effects::FxDef;

/// Scratch picture holding an effect's original (B(uv) in its later passes).
const ORIG_SCRATCH: usize = 6;
/// Scratch indices from here up are the padded effect canvases (`set_pad`).
pub const PAD0: usize = 100;
pub const PAD1: usize = 101;
const PAD_ORIG: usize = 102;

pub const FMT_BGRA8: u32 = 0;
pub const FMT_R8: u32 = 1;
pub const FMT_RG8: u32 = 2;

unsafe extern "C" {
    fn mcut_mtl_default_device() -> *mut c_void;
    fn mcut_mtl_retain(obj: *mut c_void) -> *mut c_void;
    fn mcut_mtl_release(obj: *mut c_void);
    fn mcut_mtl_new_queue(dev: *mut c_void) -> *mut c_void;
    fn mcut_mtl_new_sampler(dev: *mut c_void) -> *mut c_void;
    fn mcut_mtl_new_texture(dev: *mut c_void, w: u32, h: u32, fmt: u32, render_target: bool) -> *mut c_void;
    fn mcut_mtl_upload_texture(tex: *mut c_void, data: *const u8, w: u32, h: u32, bytes_per_row: u32);
    fn mcut_mtl_tex_info(tex: *mut c_void, w: *mut u32, h: *mut u32, fmt: *mut u32);
    fn mcut_mtl_copy_texture(queue: *mut c_void, src: *mut c_void, dst: *mut c_void);
    fn mcut_mtl_compile_library(dev: *mut c_void, src: *const c_char, err_buf: *mut c_char, err_cap: usize) -> *mut c_void;
    fn mcut_mtl_new_pipeline(
        dev: *mut c_void,
        vs_lib: *mut c_void,
        vs_name: *const c_char,
        fs_lib: *mut c_void,
        fs_name: *const c_char,
        fmt: u32,
        blend_mode: i32,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut c_void;
    fn mcut_mtl_clear(queue: *mut c_void, cmd_buf_slot: *mut *mut c_void, dst: *mut c_void, r: f32, g: f32, b: f32, a: f32);
    fn mcut_mtl_draw_pass(
        queue: *mut c_void,
        cmd_buf_slot: *mut *mut c_void,
        pso: *mut c_void,
        smp: *mut c_void,
        dst: *mut c_void,
        vp_w: u32,
        vp_h: u32,
        tex0: *mut c_void,
        tex1: *mut c_void,
        params: *const c_void,
        params_len: usize,
        fx_params: *const c_void,
        fx_len: usize,
    );
    fn mcut_mtl_flush(cmd_buf_slot: *mut *mut c_void);
    fn mcut_mtl_flush_and_read(
        queue: *mut c_void,
        cmd_buf_slot: *mut *mut c_void,
        tex: *mut c_void,
        w: u32,
        h: u32,
        bpp: u32,
        out: *mut u8,
        out_len: usize,
    );
}

/// Ref-counted Objective-C Metal object handle.
pub struct MtlObj(*mut c_void);

unsafe impl Send for MtlObj {}
unsafe impl Sync for MtlObj {}

impl MtlObj {
    pub(crate) unsafe fn from_retained(p: *mut c_void) -> Option<Self> {
        if p.is_null() { None } else { Some(Self(p)) }
    }
    pub(crate) fn as_ptr(&self) -> *mut c_void {
        self.0
    }
}

impl Clone for MtlObj {
    fn clone(&self) -> Self {
        unsafe { Self(mcut_mtl_retain(self.0)) }
    }
}

impl Drop for MtlObj {
    fn drop(&mut self) {
        unsafe { mcut_mtl_release(self.0) };
    }
}

/// Handle to the shared Metal device and command queue.
#[derive(Clone)]
pub struct MetalDevice {
    pub(crate) dev: MtlObj,
    pub(crate) queue: MtlObj,
}

/// Alias matching D3D11's device type for cross-platform callers (`render.rs`, `media.rs`).
pub type GpuDevice = MetalDevice;
/// Alias matching D3D11's `ID3D11ShaderResourceView` for cross-platform callers.
pub type TexView = MtlObj;

static SHARED_DEV: OnceLock<Option<MetalDevice>> = OnceLock::new();

pub fn default_device() -> Option<MetalDevice> {
    SHARED_DEV
        .get_or_init(|| unsafe {
            let dev = MtlObj::from_retained(mcut_mtl_default_device())?;
            let queue = MtlObj::from_retained(mcut_mtl_new_queue(dev.as_ptr()))?;
            Some(MetalDevice { dev, queue })
        })
        .clone()
}

/// Built-in Metal shaders matching `gpu.rs`'s `HLSL` passes.
const BUILTIN_MSL: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct Params {
    float4 q01;
    float4 q23;
    float4 uvr;
    float4 adj;
    float4 ext;
};

struct FxParams {
    float4 fx_info;
    float4 fx_pass;
    float4 fx_p[4];
    float4 fx_pad;
};

struct V {
    float4 pos [[position]];
    float2 uv;
};

vertex V vs_main(uint id [[vertex_id]], constant Params& P [[buffer(0)]]) {
    float2 k = float2(float(id & 1u), float(id >> 1u));
    float2 c[4] = { P.q01.xy, P.q01.zw, P.q23.xy, P.q23.zw };
    V o;
    o.pos = float4(c[id], 0.0f, 1.0f);
    o.uv = mix(P.uvr.xy, P.uvr.zw, k);
    return o;
}

fragment float4 ps_layer(
    V i [[stage_in]],
    constant Params& P [[buffer(0)]],
    texture2d<float> tex0 [[texture(0)]],
    sampler smp [[sampler(0)]]
) {
    float4 c = tex0.sample(smp, i.uv);
    float3 rgb = c.rgb / max(c.a, 1e-4f);
    float l = dot(rgb, float3(0.2109f, 0.7148f, 0.0742f));
    rgb = l + (rgb - l) * P.adj.w;
    rgb = saturate(((rgb - 0.5f) * P.adj.y + 0.5f + P.adj.x * 0.5f) * P.adj.z);
    float a = c.a * P.ext.x;
    return float4(rgb * a, a);
}

fragment float4 ps_gen(
    V i [[stage_in]],
    constant FxParams& G [[buffer(1)]]
) {
    float2 size = G.fx_info.xy;
    float4 col = float4(G.fx_p[0].yzw, 1.0f);
    if (G.fx_p[0].x < 0.5f) return col;
    float2 px = i.uv * size - size * 0.5f;
    float2 hs = max(G.fx_p[1].xy * size * 0.5f, float2(0.5f));
    float soft = max(G.fx_p[1].z * min(size.x, size.y), 0.75f);
    float d;
    if (G.fx_p[0].x < 1.5f) {
        float r = G.fx_p[1].w * min(hs.x, hs.y);
        float2 q = abs(px) - hs + r;
        d = length(max(q, float2(0.0f))) + min(max(q.x, q.y), 0.0f) - r;
    } else {
        d = (length(px / hs) - 1.0f) * min(hs.x, hs.y);
    }
    return col * saturate(0.5f - d / soft);
}

fragment float4 ps_mask(
    V i [[stage_in]],
    constant Params& P [[buffer(0)]],
    texture2d<float> tex0 [[texture(0)]],
    texture2d<float> tex1 [[texture(1)]],
    sampler smp [[sampler(0)]]
) {
    return tex0.sample(smp, i.uv) * tex1.sample(smp, i.uv).a * P.ext.x;
}

fragment float4 ps_y(
    V i [[stage_in]],
    texture2d<float> tex0 [[texture(0)]],
    sampler smp [[sampler(0)]]
) {
    float3 c = tex0.sample(smp, i.uv).rgb;
    float y = dot(c, float3(0.18359f, 0.61328f, 0.0625f)) + 16.0f / 255.0f;
    return float4(y, y, y, 1.0f);
}

fragment float4 ps_uv(
    V i [[stage_in]],
    texture2d<float> tex0 [[texture(0)]],
    sampler smp [[sampler(0)]]
) {
    float3 c = tex0.sample(smp, i.uv).rgb;
    float u = dot(c, float3(-0.10156f, -0.33984f, 0.4375f)) + 0.5f;
    float v = dot(c, float3(0.4375f, -0.39844f, -0.03906f)) + 0.5f;
    return float4(u, v, 0.0f, 1.0f);
}
"#;

/// MSL prelude providing HLSL-compatible helpers and wrapping user/built-in effect
/// functions inside `struct FxCtx` so all helpers can access `A()`, `B()`, `FX`, etc.
const FX_MSL_HEADER: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct Params {
    float4 q01;
    float4 q23;
    float4 uvr;
    float4 adj;
    float4 ext;
};

struct FxParams {
    float4 fx_info;
    float4 fx_pass;
    float4 fx_p[4];
    float4 fx_pad;
};

struct V {
    float4 pos [[position]];
    float2 uv;
};

// HLSL compatibility overloads
inline float hlsl_frac(float x) { return fract(x); }
inline float2 hlsl_frac(float2 x) { return fract(x); }
inline float3 hlsl_frac(float3 x) { return fract(x); }
inline float4 hlsl_frac(float4 x) { return fract(x); }

inline float hlsl_radians(float x) { return x * 0.017453292519943295f; }
inline float2 hlsl_radians(float2 x) { return x * 0.017453292519943295f; }
inline float3 hlsl_radians(float3 x) { return x * 0.017453292519943295f; }
inline float4 hlsl_radians(float4 x) { return x * 0.017453292519943295f; }

inline float hlsl_degrees(float x) { return x * 57.29577951308232f; }

inline float hlsl_lerp(float a, float b, float t) { return mix(a, b, t); }
inline float2 hlsl_lerp(float2 a, float2 b, float t) { return mix(a, b, float2(t)); }
inline float2 hlsl_lerp(float2 a, float2 b, float2 t) { return mix(a, b, t); }
inline float2 hlsl_lerp(float2 a, float b, float t) { return mix(a, float2(b), float2(t)); }
inline float2 hlsl_lerp(float a, float2 b, float t) { return mix(float2(a), b, float2(t)); }
inline float3 hlsl_lerp(float3 a, float3 b, float t) { return mix(a, b, float3(t)); }
inline float3 hlsl_lerp(float3 a, float3 b, float3 t) { return mix(a, b, t); }
inline float3 hlsl_lerp(float3 a, float b, float t) { return mix(a, float3(b), float3(t)); }
inline float3 hlsl_lerp(float a, float3 b, float t) { return mix(float3(a), b, float3(t)); }
inline float4 hlsl_lerp(float4 a, float4 b, float t) { return mix(a, b, float4(t)); }
inline float4 hlsl_lerp(float4 a, float4 b, float4 t) { return mix(a, b, t); }
inline float4 hlsl_lerp(float4 a, float b, float t) { return mix(a, float4(b), float4(t)); }
inline float4 hlsl_lerp(float a, float4 b, float t) { return mix(float4(a), b, float4(t)); }

inline float hlsl_pow(float a, float b) { return metal::pow(a, b); }
inline float2 hlsl_pow(float2 a, float b) { return metal::pow(a, float2(b)); }
inline float2 hlsl_pow(float2 a, float2 b) { return metal::pow(a, b); }
inline float3 hlsl_pow(float3 a, float b) { return metal::pow(a, float3(b)); }
inline float3 hlsl_pow(float3 a, float3 b) { return metal::pow(a, b); }
inline float4 hlsl_pow(float4 a, float b) { return metal::pow(a, float4(b)); }
inline float4 hlsl_pow(float4 a, float4 b) { return metal::pow(a, b); }

inline float hlsl_clamp(float x, float a, float b) { return metal::clamp(x, a, b); }
inline float2 hlsl_clamp(float2 x, float a, float b) { return metal::clamp(x, float2(a), float2(b)); }
inline float2 hlsl_clamp(float2 x, float2 a, float2 b) { return metal::clamp(x, a, b); }
inline float3 hlsl_clamp(float3 x, float a, float b) { return metal::clamp(x, float3(a), float3(b)); }
inline float3 hlsl_clamp(float3 x, float3 a, float3 b) { return metal::clamp(x, a, b); }
inline float4 hlsl_clamp(float4 x, float a, float b) { return metal::clamp(x, float4(a), float4(b)); }
inline float4 hlsl_clamp(float4 x, float4 a, float4 b) { return metal::clamp(x, a, b); }

inline float hlsl_min(float a, float b) { return metal::min(a, b); }
inline float hlsl_min(float a, int b) { return metal::min(a, float(b)); }
inline float hlsl_min(int a, float b) { return metal::min(float(a), b); }
inline int hlsl_min(int a, int b) { return metal::min(a, b); }
inline uint hlsl_min(uint a, uint b) { return metal::min(a, b); }
inline float2 hlsl_min(float2 a, float2 b) { return metal::min(a, b); }
inline float2 hlsl_min(float2 a, float b) { return metal::min(a, float2(b)); }
inline float2 hlsl_min(float a, float2 b) { return metal::min(float2(a), b); }
inline float3 hlsl_min(float3 a, float3 b) { return metal::min(a, b); }
inline float3 hlsl_min(float3 a, float b) { return metal::min(a, float3(b)); }
inline float3 hlsl_min(float a, float3 b) { return metal::min(float3(a), b); }
inline float4 hlsl_min(float4 a, float4 b) { return metal::min(a, b); }
inline float4 hlsl_min(float4 a, float b) { return metal::min(a, float4(b)); }
inline float4 hlsl_min(float a, float4 b) { return metal::min(float4(a), b); }

inline float hlsl_max(float a, float b) { return metal::max(a, b); }
inline float hlsl_max(float a, int b) { return metal::max(a, float(b)); }
inline float hlsl_max(int a, float b) { return metal::max(float(a), b); }
inline int hlsl_max(int a, int b) { return metal::max(a, b); }
inline uint hlsl_max(uint a, uint b) { return metal::max(a, b); }
inline float2 hlsl_max(float2 a, float2 b) { return metal::max(a, b); }
inline float2 hlsl_max(float2 a, float b) { return metal::max(a, float2(b)); }
inline float2 hlsl_max(float a, float2 b) { return metal::max(float2(a), b); }
inline float3 hlsl_max(float3 a, float3 b) { return metal::max(a, b); }
inline float3 hlsl_max(float3 a, float b) { return metal::max(a, float3(b)); }
inline float3 hlsl_max(float a, float3 b) { return metal::max(float3(a), b); }
inline float4 hlsl_max(float4 a, float4 b) { return metal::max(a, b); }
inline float4 hlsl_max(float4 a, float b) { return metal::max(a, float4(b)); }
inline float4 hlsl_max(float a, float4 b) { return metal::max(float4(a), b); }

inline float hlsl_fmod(float x, float y) { return metal::fmod(x, y); }
inline float2 hlsl_fmod(float2 x, float2 y) { return metal::fmod(x, y); }
inline float2 hlsl_fmod(float2 x, float y) { return metal::fmod(x, float2(y)); }
inline float3 hlsl_fmod(float3 x, float3 y) { return metal::fmod(x, y); }
inline float3 hlsl_fmod(float3 x, float y) { return metal::fmod(x, float3(y)); }
inline float4 hlsl_fmod(float4 x, float4 y) { return metal::fmod(x, y); }
inline float4 hlsl_fmod(float4 x, float y) { return metal::fmod(x, float4(y)); }

inline float hlsl_step(float e, float x) { return metal::step(e, x); }
inline float2 hlsl_step(float2 e, float2 x) { return metal::step(e, x); }
inline float2 hlsl_step(float e, float2 x) { return metal::step(float2(e), x); }
inline float3 hlsl_step(float3 e, float3 x) { return metal::step(e, x); }
inline float3 hlsl_step(float e, float3 x) { return metal::step(float3(e), x); }
inline float4 hlsl_step(float4 e, float4 x) { return metal::step(e, x); }
inline float4 hlsl_step(float e, float4 x) { return metal::step(float4(e), x); }

inline float hlsl_smoothstep(float a, float b, float x) { return metal::smoothstep(a, b, x); }
inline float2 hlsl_smoothstep(float a, float b, float2 x) { return metal::smoothstep(float2(a), float2(b), x); }
inline float3 hlsl_smoothstep(float a, float b, float3 x) { return metal::smoothstep(float3(a), float3(b), x); }
inline float4 hlsl_smoothstep(float a, float b, float4 x) { return metal::smoothstep(float4(a), float4(b), x); }

inline float hlsl_ddx(float x) { return dfdx(x); }
inline float2 hlsl_ddx(float2 x) { return dfdx(x); }
inline float3 hlsl_ddx(float3 x) { return dfdx(x); }
inline float4 hlsl_ddx(float4 x) { return dfdx(x); }
inline float hlsl_ddy(float x) { return dfdy(x); }
inline float2 hlsl_ddy(float2 x) { return dfdy(x); }
inline float3 hlsl_ddy(float3 x) { return dfdy(x); }
inline float4 hlsl_ddy(float4 x) { return dfdy(x); }

// Scalar/vector broadcast swizzle helpers (HLSL allows `float_expr.xxx`)
inline float2 hlsl_xx(float v) { return float2(v); }
inline float2 hlsl_xx(float2 v) { return v.xx; }
inline float2 hlsl_xx(float3 v) { return v.xx; }
inline float2 hlsl_xx(float4 v) { return v.xx; }
inline float3 hlsl_xxx(float v) { return float3(v); }
inline float3 hlsl_xxx(float2 v) { return v.xxx; }
inline float3 hlsl_xxx(float3 v) { return v.xxx; }
inline float3 hlsl_xxx(float4 v) { return v.xxx; }
inline float4 hlsl_xxxx(float v) { return float4(v); }
inline float4 hlsl_xxxx(float2 v) { return v.xxxx; }
inline float4 hlsl_xxxx(float3 v) { return v.xxxx; }
inline float4 hlsl_xxxx(float4 v) { return v.xxxx; }

// Vector-capable ternary helper: handles both bool and boolN conditions and scalar/vector branches
template<typename T> inline T hlsl_sel(bool c, T a, T b) { return c ? a : b; }
inline float hlsl_sel(bool c, float a, int b) { return c ? a : float(b); }
inline float hlsl_sel(bool c, int a, float b) { return c ? float(a) : b; }
inline float2 hlsl_sel(bool c, float2 a, float b) { return c ? a : float2(b); }
inline float2 hlsl_sel(bool c, float a, float2 b) { return c ? float2(a) : b; }
inline float2 hlsl_sel(bool c, float2 a, int b) { return c ? a : float2(float(b)); }
inline float2 hlsl_sel(bool c, int a, float2 b) { return c ? float2(float(a)) : b; }
inline float3 hlsl_sel(bool c, float3 a, float b) { return c ? a : float3(b); }
inline float3 hlsl_sel(bool c, float a, float3 b) { return c ? float3(a) : b; }
inline float3 hlsl_sel(bool c, float3 a, int b) { return c ? a : float3(float(b)); }
inline float3 hlsl_sel(bool c, int a, float3 b) { return c ? float3(float(a)) : b; }
inline float4 hlsl_sel(bool c, float4 a, float b) { return c ? a : float4(b); }
inline float4 hlsl_sel(bool c, float a, float4 b) { return c ? float4(a) : b; }
inline float4 hlsl_sel(bool c, float4 a, int b) { return c ? a : float4(float(b)); }
inline float4 hlsl_sel(bool c, int a, float4 b) { return c ? float4(float(a)) : b; }
inline float2 hlsl_sel(bool2 c, float2 a, float2 b) { return select(b, a, c); }
inline float2 hlsl_sel(bool2 c, float2 a, float b) { return select(float2(b), a, c); }
inline float2 hlsl_sel(bool2 c, float a, float2 b) { return select(b, float2(a), c); }
inline float2 hlsl_sel(bool2 c, float a, float b) { return select(float2(b), float2(a), c); }
inline float3 hlsl_sel(bool3 c, float3 a, float3 b) { return select(b, a, c); }
inline float3 hlsl_sel(bool3 c, float3 a, float b) { return select(float3(b), a, c); }
inline float3 hlsl_sel(bool3 c, float a, float3 b) { return select(b, float3(a), c); }
inline float3 hlsl_sel(bool3 c, float a, float b) { return select(float3(b), float3(a), c); }
inline float4 hlsl_sel(bool4 c, float4 a, float4 b) { return select(b, a, c); }
inline float4 hlsl_sel(bool4 c, float4 a, float b) { return select(float4(b), a, c); }
inline float4 hlsl_sel(bool4 c, float a, float4 b) { return select(b, float4(a), c); }
inline float4 hlsl_sel(bool4 c, float a, float b) { return select(float4(b), float4(a), c); }

#define frac hlsl_frac
#define radians hlsl_radians
#define degrees hlsl_degrees
#define lerp hlsl_lerp
#define pow hlsl_pow
#define clamp hlsl_clamp
#define min hlsl_min
#define max hlsl_max
#define fmod hlsl_fmod
#define step hlsl_step
#define smoothstep hlsl_smoothstep
#define ddx hlsl_ddx
#define ddy hlsl_ddy

#define SIZE FX.fx_info.xy
#define PX (1.0f / FX.fx_info.xy)
#define REF (FX.fx_info.y / 1080.0f)
#define TIME FX.fx_info.z
#define PROGRESS FX.fx_info.w
#define PASS FX.fx_pass.x

struct FxCtx {
    constant Params& P;
    constant FxParams& FX;
    texture2d<float> tex0;
    texture2d<float> tex1;
    sampler smp;

    float2 fx_tex(float2 uv) const { return uv * (1.0f + FX.fx_pad.zw) + FX.fx_pad.xy; }
    float4 A(float2 uv) const { return tex0.sample(smp, fx_tex(uv), level(0)); }
    float4 B(float2 uv) const { return tex1.sample(smp, fx_tex(uv), level(0)); }
    bool inside(float2 uv) const { return all(uv >= 0.0f) && all(uv <= 1.0f); }
    bool on_canvas(float2 uv) const { float2 t = fx_tex(uv); return all(t >= 0.0f) && all(t <= 1.0f); }
    float4 Ab(float2 uv) const { return on_canvas(uv) ? A(uv) : float4(0.0f); }
    float4 Bb(float2 uv) const { return on_canvas(uv) ? B(uv) : float4(0.0f); }
"#;

/// Translate an mCut HLSL effect/transition shader (as assembled by `effects::parse`)
/// into valid Metal Shading Language with a `ps_fx` fragment entry point.
pub fn hlsl_to_msl(src: &str) -> String {
    let is_transition = src.contains("return transition(i.uv)");

    // Extract everything after the standard HLSL PRELUDE and before `float4 ps_fx`.
    let body_start = src
        .find("float4 Bb(float2 uv)")
        .and_then(|pos| src[pos..].find('\n').map(|nl| pos + nl + 1))
        .unwrap_or(0);
    let body_end = src.rfind("float4 ps_fx(").unwrap_or(src.len());
    let raw_body = &src[body_start..body_end];

    let mut defines = String::new();
    let mut code_lines: Vec<String> = Vec::new();
    for line in raw_body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("#line ") {
            continue;
        }
        if trimmed.starts_with("#define ") {
            // Parameter defines: `#define name fx_p[0].x` -> `#define name FX.fx_p[0].x`
            let rewritten = line.replace("fx_p[", "FX.fx_p[");
            defines.push_str(&rewritten);
            defines.push('\n');
            continue;
        }
        code_lines.push(line.to_string());
    }

    let cleaned = transform_hlsl_body(&code_lines.join("\n"));

    let mut msl = String::with_capacity(FX_MSL_HEADER.len() + defines.len() + cleaned.len() + 512);
    msl.push_str(FX_MSL_HEADER);
    msl.push('\n');
    msl.push_str(&defines);
    msl.push_str(&cleaned);
    msl.push_str("\n};\n\nfragment float4 ps_fx(\n");
    msl.push_str("    V i [[stage_in]],\n");
    msl.push_str("    constant Params& P [[buffer(0)]],\n");
    msl.push_str("    constant FxParams& FX [[buffer(1)]],\n");
    msl.push_str("    texture2d<float> tex0 [[texture(0)]],\n");
    msl.push_str("    texture2d<float> tex1 [[texture(1)]],\n");
    msl.push_str("    sampler smp [[sampler(0)]]\n");
    msl.push_str(") {\n    FxCtx ctx{P, FX, tex0, tex1, smp};\n");
    if is_transition {
        msl.push_str("    return ctx.transition(i.uv);\n");
    } else {
        msl.push_str("    return ctx.effect(i.uv);\n");
    }
    msl.push_str("}\n");
    msl
}

/// Transform HLSL shader body statements/expressions into MSL-compatible C++14 code.
fn transform_hlsl_body(body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 256);
    // Strip HLSL loop/unroll attributes.
    let s = body.replace("[loop]", "").replace("[unroll]", "").replace("[branch]", "").replace("[flatten]", "");

    // Track current function return type so `return 0;` can be typed accurately.
    let mut cur_ret = "float4";
    for raw_line in s.lines() {
        let mut line = raw_line.to_string();
        // Split off trailing `//` comment so transforms don't touch comments.
        let (code_part, comment_part) = split_comment(&line);
        let trimmed = code_part.trim();

        // Detect top-level function definitions to track return type.
        if !trimmed.starts_with("if ")
            && !trimmed.starts_with("for ")
            && !trimmed.starts_with("while ")
            && !trimmed.starts_with("return ")
            && trimmed.contains('(')
        {
            for ty in ["float4", "float3", "float2", "float", "int4", "int3", "int2", "int", "uint", "bool"] {
                if let Some(rest) = trimmed.strip_prefix(ty) {
                    if rest.starts_with(char::is_whitespace) && rest.contains('(') && !rest.contains('=') {
                        cur_ret = ty;
                        break;
                    }
                }
            }
        }

        let mut code = code_part.to_string();

        // 1. Rewrite `static const` inside functions/struct to `constant` or `const`.
        code = code.replace("static const ", "const ");

        // 2. Rewrite vector zero/scalar initializations like `float4 acc = 0;` or `float2 p = 0, q = 0;`
        code = rewrite_vector_inits(&code);

        // 3. Rewrite `return 0;` in vector-returning functions -> `return float4(0.0f);`
        if matches!(cur_ret, "float2" | "float3" | "float4") {
            code = rewrite_return_zero(&code, cur_ret);
        }

        // 4. Rewrite scalar-compatible broadcast swizzles `.xxxx`, `.xxx`, `.xx`.
        if code.contains(".xx") {
            code = rewrite_swizzles(&code);
        }

        // 5. Rewrite ternary expressions with `hlsl_sel(...)` where needed (handles both
        //    component-wise vector conditions like `c.rgb > t ? ...` and mixed scalar/vector
        //    branches like `unsafe ? 0 : A(uv)`).
        if code.contains('?') && code.contains(':') {
            code = rewrite_ternaries(&code);
        }

        // 5. Rewrite `mul(a, b)` -> `((a) * (b))` if ever used in custom shaders.
        // (Left untouched unless needed; none of built-ins use `mul`.)

        line = format!("{code}{comment_part}");
        out.push_str(&line);
        out.push('\n');
    }
    out
}

fn split_comment(line: &str) -> (&str, &str) {
    if let Some(idx) = line.find("//") {
        (&line[..idx], &line[idx..])
    } else {
        (line, "")
    }
}

/// Rewrite `<postfix>.xxxx`, `<postfix>.xxx`, `<postfix>.xx` into `hlsl_xxxx(<postfix>)`, etc.
fn rewrite_swizzles(code: &str) -> String {
    let mut s = code.to_string();
    for (swiz, helper) in [(".xxxx", "hlsl_xxxx"), (".xxx", "hlsl_xxx"), (".xx", "hlsl_xx")] {
        let mut search_from = 0;
        while let Some(rel) = s[search_from..].find(swiz) {
            let dot = search_from + rel;
            let after = dot + swiz.len();
            // Ensure `.xxx` isn't followed by another identifier char (e.g. `.xxz` or `.xxx1`).
            if s.as_bytes().get(after).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_') {
                search_from = after;
                continue;
            }
            // Walk backwards over the postfix receiver: `ident`, `(expr)`, `fn(args)`, `a.b`, `a[i]`.
            let start = find_postfix_start(&s, dot);
            if start < dot {
                let recv = s[start..dot].to_string();
                let repl = format!("{helper}({recv})");
                s.replace_range(start..after, &repl);
                search_from = start + repl.len();
            } else {
                search_from = after;
            }
        }
    }
    s
}

fn find_postfix_start(s: &str, mut pos: usize) -> usize {
    let b = s.as_bytes();
    while pos > 0 {
        let c = b[pos - 1];
        if c == b')' || c == b']' {
            let (open, close) = if c == b')' { (b'(', b')') } else { (b'[', b']') };
            let mut depth = 0i32;
            let mut i = pos;
            while i > 0 {
                i -= 1;
                if b[i] == close {
                    depth += 1;
                } else if b[i] == open {
                    depth -= 1;
                    if depth == 0 {
                        pos = i;
                        break;
                    }
                }
            }
            // Continue walking back if this was a function call `foo(...)` or member `a.b(...)`.
            if pos > 0 && (b[pos - 1].is_ascii_alphanumeric() || b[pos - 1] == b'_') {
                continue;
            }
            break;
        } else if c.is_ascii_alphanumeric() || c == b'_' {
            while pos > 0 && (b[pos - 1].is_ascii_alphanumeric() || b[pos - 1] == b'_') {
                pos -= 1;
            }
            if pos > 0 && b[pos - 1] == b'.' {
                pos -= 1;
                continue;
            }
            break;
        } else {
            break;
        }
    }
    pos
}

fn rewrite_return_zero(code: &str, ret_ty: &str) -> String {
    // Match `return 0;` or `return 0.0;`
    let mut res = code.to_string();
    for pat in ["return 0;", "return 0.0;", "return 0.0f;"] {
        if res.contains(pat) {
            res = res.replace(pat, &format!("return {ret_ty}(0.0f);"));
        }
    }
    res
}

/// Rewrite HLSL shorthand `float4 a = 0, b = 0;` -> `float4 a = float4(0), b = float4(0);`
fn rewrite_vector_inits(code: &str) -> String {
    let trimmed = code.trim_start();
    let indent_len = code.len() - trimmed.len();
    let indent = &code[..indent_len];

    let vec_ty = ["float4", "float3", "float2", "int4", "int3", "int2", "uint4", "uint3", "uint2"]
        .into_iter()
        .find(|ty| trimmed.starts_with(ty) && trimmed[ty.len()..].starts_with(char::is_whitespace));
    let Some(ty) = vec_ty else {
        return code.to_string();
    };
    // Skip function signatures (contain `(` before `=` or no `=`).
    let rest = &trimmed[ty.len()..];
    let Some(eq_pos) = rest.find('=') else {
        return code.to_string();
    };
    if rest[..eq_pos].contains('(') {
        return code.to_string();
    }

    // Split top-level comma-separated declarators before `;`.
    let has_semi = rest.trim_end().ends_with(';');
    let decls_str = rest.trim_end().strip_suffix(';').unwrap_or(rest);
    let parts = split_top_level(decls_str, ',');
    let mut rebuilt = Vec::with_capacity(parts.len());
    for part in parts {
        if let Some((lhs, rhs)) = split_first_assign(part) {
            let rhs_t = rhs.trim();
            if is_plain_scalar_literal(rhs_t) {
                rebuilt.push(format!("{lhs}= {ty}({rhs_t})"));
                continue;
            }
        }
        rebuilt.push(part.to_string());
    }
    let joined = rebuilt.join(",");
    if has_semi {
        format!("{indent}{ty}{joined};")
    } else {
        format!("{indent}{ty}{joined}")
    }
}

fn is_plain_scalar_literal(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() {
        return false;
    }
    let s = s.strip_prefix('-').unwrap_or(s);
    let s = s.strip_suffix('f').or_else(|| s.strip_suffix('u')).unwrap_or(s);
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn split_first_assign(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' if depth == 0 => {
                let prev = i.checked_sub(1).map(|j| bytes[j]);
                let next = bytes.get(i + 1).copied();
                if !matches!(prev, Some(b'=' | b'!' | b'<' | b'>')) && next != Some(b'=') {
                    return Some((&s[..i], &s[i + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            c if c == sep && depth == 0 => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Rewrite ternary expressions `cond ? a : b` inside a statement/expression into
/// `hlsl_sel((cond), (a), (b))`, so Metal handles both vector conditions (`bool3`)
/// and mixed scalar/vector branches (`cond ? 0 : float4(...)`).
fn rewrite_ternaries(code: &str) -> String {
    // Handle `return <expr>;` or `<lhs> = <expr>;` or `if (...) <stmt>` cleanly by
    // recursively parsing any top-level or parenthesized ternary expression.
    rewrite_stmt_ternaries(code)
}

fn rewrite_stmt_ternaries(s: &str) -> String {
    let bytes = s.as_bytes();
    // If there's no `?`, fast path.
    if !bytes.contains(&b'?') {
        return s.to_string();
    }

    // Split on `;` at depth 0 first (handles multi-statement lines like `if (x) a = ...; else b = ...;`).
    if bytes.contains(&b';') {
        let mut out = String::with_capacity(s.len() + 32);
        let mut depth = 0i32;
        let mut start = 0;
        for (i, ch) in s.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ';' if depth == 0 => {
                    out.push_str(&rewrite_single_stmt(&s[start..i]));
                    out.push(';');
                    start = i + 1;
                }
                _ => {}
            }
        }
        out.push_str(&rewrite_single_stmt(&s[start..]));
        return out;
    }
    rewrite_single_stmt(s)
}

fn rewrite_single_stmt(s: &str) -> String {
    if !s.contains('?') {
        return s.to_string();
    }
    // Check for `return <expr>`
    let trimmed = s.trim_start();
    let indent = &s[..s.len() - trimmed.len()];

    // Handle leading `if (...) ` or `else if (...) ` or `else `
    if let Some((prefix, rest)) = strip_control_prefix(trimmed) {
        return format!("{indent}{prefix}{}", rewrite_single_stmt(rest));
    }
    if let Some(rest) = trimmed.strip_prefix("return ") {
        return format!("{indent}return {}", rewrite_expr(rest));
    }
    if let Some(rest) = trimmed.strip_prefix("return\t") {
        return format!("{indent}return {}", rewrite_expr(rest));
    }

    // Handle assignment (`lhs = rhs`, `lhs *= rhs`, `lhs += rhs`, etc.) at depth 0
    if let Some((lhs, op, rhs)) = split_assignment_op(trimmed) {
        return format!("{indent}{lhs}{op}{}", rewrite_expr(rhs));
    }

    format!("{indent}{}", rewrite_expr(trimmed))
}

fn strip_control_prefix(s: &str) -> Option<(&str, &str)> {
    if let Some(rest) = s.strip_prefix("else ") {
        let rest_t = rest.trim_start();
        let consumed = s.len() - rest_t.len();
        return Some((&s[..consumed], rest_t));
    }
    if s.starts_with("if") && s[2..].trim_start().starts_with('(') {
        let paren_start = s.find('(')?;
        let mut depth = 0i32;
        for (i, ch) in s[paren_start..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let end = paren_start + i + 1;
                        let after = s[end..].trim_start();
                        let consumed = s.len() - after.len();
                        if !after.is_empty() && !after.starts_with('{') {
                            return Some((&s[..consumed], after));
                        }
                        return None;
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn split_assignment_op(s: &str) -> Option<(&str, &str, &str)> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' if depth == 0 => {
                let prev = i.checked_sub(1).map(|j| bytes[j]);
                let next = bytes.get(i + 1).copied();
                if next == Some(b'=') {
                    continue;
                }
                if matches!(prev, Some(b'=' | b'!' | b'<' | b'>')) {
                    continue;
                }
                if matches!(prev, Some(b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^')) {
                    return Some((&s[..i - 1], &s[i - 1..i + 1], &s[i + 1..]));
                }
                return Some((&s[..i], "=", &s[i + 1..]));
            }
            _ => {}
        }
    }
    None
}

fn rewrite_expr(expr: &str) -> String {
    let trimmed = expr.trim();
    if !trimmed.contains('?') {
        return expr.to_string();
    }
    // First, check if there is a top-level `?` ... `:` in `trimmed`.
    if let Some((q_pos, c_pos)) = find_top_level_ternary(trimmed) {
        let cond = rewrite_expr(&trimmed[..q_pos]);
        let t_branch = rewrite_expr(&trimmed[q_pos + 1..c_pos]);
        let f_branch = rewrite_expr(&trimmed[c_pos + 1..]);
        // Only wrap in `hlsl_sel` when needed (always safe for float/vec/int, except if
        // cond/branches are bool-returning expressions like `(uv.x < 0.5 ? q.x < 0.5 : q.x > 0.5)`).
        // `template<typename T> inline T hlsl_sel(bool c, T a, T b)` handles `bool` too!
        let lead = &expr[..expr.len() - expr.trim_start().len()];
        let trail = &expr[expr.trim_end().len()..];
        return format!("{lead}hlsl_sel(({cond}), ({t_branch}), ({f_branch})){trail}");
    }

    // Otherwise, recurse into parenthesized sub-expressions and function call arguments!
    let mut out = String::with_capacity(expr.len() + 32);
    let mut i = 0;
    let bytes = expr.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'(' {
            // Find matching ')'
            let mut depth = 0i32;
            let mut end = i;
            for j in i..bytes.len() {
                match bytes[j] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = j;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if end > i {
                let inner = &expr[i + 1..end];
                out.push('(');
                if inner.contains('?') {
                    // Could be comma-separated function arguments
                    let args = split_top_level(inner, ',');
                    let rewritten: Vec<String> = args.into_iter().map(rewrite_expr).collect();
                    out.push_str(&rewritten.join(","));
                } else {
                    out.push_str(inner);
                }
                out.push(')');
                i = end + 1;
                continue;
            }
        }
        let ch = expr[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_top_level_ternary(s: &str) -> Option<(usize, usize)> {
    let mut depth = 0i32;
    let mut q_pos = None;
    let mut nested_q = 0i32;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '?' if depth == 0 => {
                if q_pos.is_none() {
                    q_pos = Some(i);
                } else {
                    nested_q += 1;
                }
            }
            ':' if depth == 0 && q_pos.is_some() => {
                if nested_q == 0 {
                    return Some((q_pos.unwrap(), i));
                } else {
                    nested_q -= 1;
                }
            }
            _ => {}
        }
    }
    None
}

/// Compile an HLSL shader entry point via HLSL→MSL translation + Metal library compiler.
/// Cached by `(src, entry)` just like D3D11's `gpu::compile`.
pub fn compile(src: &str, entry: &str, _target: &str) -> Result<Vec<u8>> {
    type Slot = Arc<OnceLock<std::result::Result<Vec<u8>, String>>>;
    static DONE: Mutex<Vec<((String, String), Slot)>> = Mutex::new(Vec::new());
    let slot = {
        let mut d = DONE.lock().unwrap();
        match d.iter().find(|x| x.0.0 == src && x.0.1 == entry) {
            Some(x) => x.1.clone(),
            None => {
                if d.len() > 400 {
                    d.remove(0);
                }
                let s = Slot::default();
                d.push(((src.to_string(), entry.to_string()), s.clone()));
                s
            }
        }
    };
    slot.get_or_init(|| compile_now(src, entry).map_err(|e| format!("{e:#}")))
        .clone()
        .map_err(anyhow::Error::msg)
}

fn compile_library_raw(dev: &MetalDevice, msl: &str) -> Result<MtlObj> {
    let c_src = CString::new(msl).context("NUL byte in shader source")?;
    let mut err = [0u8; 2048];
    let lib = unsafe {
        mcut_mtl_compile_library(
            dev.dev.as_ptr(),
            c_src.as_ptr(),
            err.as_mut_ptr() as *mut c_char,
            err.len(),
        )
    };
    match unsafe { MtlObj::from_retained(lib) } {
        Some(l) => Ok(l),
        None => {
            let msg = unsafe { CStr::from_ptr(err.as_ptr() as *const c_char) }
                .to_string_lossy()
                .trim()
                .to_string();
            bail!("{msg}");
        }
    }
}

fn compile_now(src: &str, _entry: &str) -> Result<Vec<u8>> {
    let dev = default_device().context("no Metal GPU device available")?;
    let msl = hlsl_to_msl(src);
    let _lib = compile_library_raw(&dev, &msl)?;
    Ok(msl.into_bytes())
}

/// A texture the shaders can read.
pub struct Tex {
    pub tex: MtlObj,
    pub srv: TexView,
    pub w: u32,
    pub h: u32,
    pub fmt: u32,
}

struct Target {
    tex: MtlObj,
    w: u32,
    h: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    q01: [f32; 4],
    q23: [f32; 4],
    uvr: [f32; 4],
    adj: [f32; 4],
    ext: [f32; 4],
}

impl Params {
    fn full() -> Params {
        Params {
            q01: [-1.0, 1.0, 1.0, 1.0],
            q23: [-1.0, -1.0, 1.0, -1.0],
            uvr: [0.0, 0.0, 1.0, 1.0],
            adj: [0.0, 1.0, 1.0, 1.0],
            ext: [1.0, 0.0, 0.0, 0.0],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FxParams {
    info: [f32; 4],
    pass: [f32; 4],
    p: [f32; 16],
    pad: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dst {
    Out,
    S(usize),
}

/// Serializes GPU compositing across threads (matches D3D11 `Lock`).
pub struct Lock(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[derive(Clone, Copy)]
pub struct Adjust {
    pub bright: f32,
    pub contrast: f32,
    pub gain: f32,
    pub sat: f32,
    pub opacity: f32,
}

impl Adjust {
    pub const NONE: Adjust = Adjust { bright: 0.0, contrast: 1.0, gain: 1.0, sat: 1.0, opacity: 1.0 };
}

/// Pre-compiled pipeline variants for a fragment shader: `[no_blend, normal, lighten, add, multiply, screen]`.
#[derive(Clone)]
struct PipeSet {
    no_blend: MtlObj,
    blends: [MtlObj; 5],
}

impl PipeSet {
    fn new(dev: &MetalDevice, vs_lib: &MtlObj, fs_lib: &MtlObj, fs_name: &str, fmt: u32) -> Result<Self> {
        let mk = |blend: i32| -> Result<MtlObj> {
            let vs_c = CString::new("vs_main").unwrap();
            let fs_c = CString::new(fs_name).unwrap();
            let mut err = [0u8; 1024];
            let p = unsafe {
                mcut_mtl_new_pipeline(
                    dev.dev.as_ptr(),
                    vs_lib.as_ptr(),
                    vs_c.as_ptr(),
                    fs_lib.as_ptr(),
                    fs_c.as_ptr(),
                    fmt,
                    blend,
                    err.as_mut_ptr() as *mut c_char,
                    err.len(),
                )
            };
            unsafe { MtlObj::from_retained(p) }.ok_or_else(|| {
                let msg = unsafe { CStr::from_ptr(err.as_ptr() as *const c_char) }
                    .to_string_lossy()
                    .trim()
                    .to_string();
                anyhow::anyhow!("Metal pipeline error: {msg}")
            })
        };
        Ok(PipeSet {
            no_blend: mk(-1)?,
            blends: [mk(0)?, mk(1)?, mk(2)?, mk(3)?, mk(4)?],
        })
    }

    fn get(&self, blend: Option<usize>) -> &MtlObj {
        match blend {
            None => &self.no_blend,
            Some(i) => self.blends.get(i).unwrap_or(&self.blends[0]),
        }
    }
}

pub struct Painter {
    dev: MetalDevice,
    builtin_lib: MtlObj,
    ps_layer: PipeSet,
    ps_gen: PipeSet,
    ps_mask: PipeSet,
    ps_y: MtlObj,
    ps_uv: MtlObj,
    smp: MtlObj,
    /// Pending Metal command buffer, committed on readback or drop.
    cmd_buf: std::cell::Cell<*mut c_void>,
    /// Current effect constants passed to subsequent `pass` calls.
    cur_fx: std::cell::Cell<FxParams>,
    out: Target,
    nv12: Option<(Target, Target)>,
    scratch: Vec<Target>,
    small: Vec<((u32, u32, u32), [Target; 2])>,
    padded: Vec<Target>,
    pad: (u32, u32),
    shaders: Vec<((String, u64), Option<PipeSet>)>,
    pub w: u32,
    pub h: u32,
}

// Painter is only used from the single thread that owns it (Compositor).
unsafe impl Send for Painter {}

impl Drop for Painter {
    fn drop(&mut self) {
        let mut slot = self.cmd_buf.get();
        if !slot.is_null() {
            unsafe { mcut_mtl_flush(&mut slot) };
            self.cmd_buf.set(std::ptr::null_mut());
        }
    }
}

impl Painter {
    pub fn new(dev: &MetalDevice, w: u32, h: u32) -> Result<Self> {
        let builtin_lib = compile_library_raw(dev, BUILTIN_MSL).context("compile built-in Metal shaders")?;
        let ps_layer = PipeSet::new(dev, &builtin_lib, &builtin_lib, "ps_layer", FMT_BGRA8)?;
        let ps_gen = PipeSet::new(dev, &builtin_lib, &builtin_lib, "ps_gen", FMT_BGRA8)?;
        let ps_mask = PipeSet::new(dev, &builtin_lib, &builtin_lib, "ps_mask", FMT_BGRA8)?;
        let mk_single = |fs: &str, fmt: u32| -> Result<MtlObj> {
            let vs_c = CString::new("vs_main").unwrap();
            let fs_c = CString::new(fs).unwrap();
            let mut err = [0u8; 512];
            let p = unsafe {
                mcut_mtl_new_pipeline(
                    dev.dev.as_ptr(),
                    builtin_lib.as_ptr(),
                    vs_c.as_ptr(),
                    builtin_lib.as_ptr(),
                    fs_c.as_ptr(),
                    fmt,
                    -1,
                    err.as_mut_ptr() as *mut c_char,
                    err.len(),
                )
            };
            unsafe { MtlObj::from_retained(p) }.context("Metal NV12 pipeline")
        };
        let ps_y = mk_single("ps_y", FMT_R8)?;
        let ps_uv = mk_single("ps_uv", FMT_RG8)?;
        let smp = unsafe { MtlObj::from_retained(mcut_mtl_new_sampler(dev.dev.as_ptr())) }.context("Metal sampler")?;
        let out = make_target(dev, w, h, FMT_BGRA8)?;
        Ok(Painter {
            dev: dev.clone(),
            builtin_lib,
            ps_layer,
            ps_gen,
            ps_mask,
            ps_y,
            ps_uv,
            smp,
            cmd_buf: std::cell::Cell::new(std::ptr::null_mut()),
            cur_fx: std::cell::Cell::new(FxParams::default()),
            out,
            nv12: None,
            scratch: Vec::new(),
            small: Vec::new(),
            padded: Vec::new(),
            pad: (0, 0),
            shaders: Vec::new(),
            w,
            h,
        })
    }

    pub fn lock(&self) -> Lock {
        static GLOBAL_LOCK: Mutex<()> = Mutex::new(());
        Lock(GLOBAL_LOCK.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn clear_tex(&self, tex: &MtlObj, r: f32, g: f32, b: f32, a: f32) {
        let mut slot = self.cmd_buf.get();
        unsafe {
            mcut_mtl_clear(self.dev.queue.as_ptr(), &mut slot, tex.as_ptr(), r, g, b, a);
        }
        self.cmd_buf.set(slot);
    }

    pub fn clear(&self) {
        self.clear_tex(&self.out.tex, 0.0, 0.0, 0.0, 1.0);
    }

    pub fn draw_quad(&self, src: &TexView, q: [[f32; 2]; 4], a: Adjust, blend: u8, dst: Dst) {
        let (ox, oy, tw, th) = match dst {
            Dst::Out => (0.0, 0.0, self.w, self.h),
            Dst::S(i) => self.geom(i),
        };
        let (w, h) = (tw as f32, th as f32);
        let n = |p: [f32; 2]| [(p[0] + ox) / w * 2.0 - 1.0, 1.0 - (p[1] + oy) / h * 2.0];
        let (c0, c1, c2, c3) = (n(q[0]), n(q[1]), n(q[2]), n(q[3]));
        let p = Params {
            q01: [c0[0], c0[1], c1[0], c1[1]],
            q23: [c2[0], c2[1], c3[0], c3[1]],
            uvr: [0.0, 0.0, 1.0, 1.0],
            adj: [a.bright, a.contrast, a.gain, a.sat],
            ext: [a.opacity, 0.0, 0.0, 0.0],
        };
        let Some(dst_tex) = self.dst_tex(dst) else { return };
        self.pass_pso(self.ps_layer.get(Some(blend as usize)), &[src], &dst_tex, (tw, th), &p);
    }

    fn tgt(&self, i: usize) -> Option<&Target> {
        if i >= PAD0 { self.padded.get(i - PAD0) } else { self.scratch.get(i) }
    }

    fn dst_tex(&self, d: Dst) -> Option<MtlObj> {
        match d {
            Dst::Out => Some(self.out.tex.clone()),
            Dst::S(i) => self.tgt(i).map(|t| t.tex.clone()),
        }
    }

    pub fn set_pad(&mut self, px: u32, py: u32) {
        self.pad = (px, py);
    }

    fn geom(&self, i: usize) -> (f32, f32, u32, u32) {
        if i >= PAD0 {
            (self.pad.0 as f32, self.pad.1 as f32, self.w + 2 * self.pad.0, self.h + 2 * self.pad.1)
        } else {
            (0.0, 0.0, self.w, self.h)
        }
    }

    pub fn clear_scratch(&mut self, i: usize) -> Result<()> {
        if i >= PAD0 {
            let (_, _, tw, th) = self.geom(i);
            let k = i - PAD0;
            if self.padded.get(k).is_some_and(|t| t.w != tw || t.h != th) {
                self.padded.truncate(k);
            }
            while self.padded.len() <= k {
                self.padded.push(make_target(&self.dev, tw, th, FMT_BGRA8)?);
            }
            let tex = self.padded[k].tex.clone();
            self.clear_tex(&tex, 0.0, 0.0, 0.0, 0.0);
            return Ok(());
        }
        while self.scratch.len() <= i {
            self.scratch.push(make_target(&self.dev, self.w, self.h, FMT_BGRA8)?);
        }
        let tex = self.scratch[i].tex.clone();
        self.clear_tex(&tex, 0.0, 0.0, 0.0, 0.0);
        Ok(())
    }

    pub fn copy_scratch(&mut self, from: usize, to: usize) -> Result<()> {
        self.clear_scratch(to)?;
        let src = self.scratch_view(from).context("scratch")?;
        let dst = self.dst_tex(Dst::S(to)).context("scratch")?;
        let (_, _, tw, th) = self.geom(to);
        self.pass_pso(self.ps_layer.get(None), &[&src], &dst, (tw, th), &Params::full());
        Ok(())
    }

    pub fn out_view(&self) -> Option<TexView> {
        Some(self.out.tex.clone())
    }

    pub fn scratch_view(&self, i: usize) -> Option<TexView> {
        self.tgt(i).map(|t| t.tex.clone())
    }

    fn fx_geom(&self, i: usize) -> (Params, [f32; 4]) {
        let (ox, oy, tw, th) = self.geom(i);
        let (w, h) = (self.w as f32, self.h as f32);
        let mut p = Params::full();
        p.uvr = [-ox / w, -oy / h, 1.0 + ox / w, 1.0 + oy / h];
        (p, [ox / tw as f32, oy / th as f32, w / tw as f32 - 1.0, h / th as f32 - 1.0])
    }

    pub fn generate(&mut self, vals: &[f32; 8], i: usize) -> Result<()> {
        self.clear_scratch(i)?;
        let mut fp = FxParams { info: [self.w as f32, self.h as f32, 0.0, 0.0], ..Default::default() };
        fp.p[..8].copy_from_slice(vals);
        let dst = self.dst_tex(Dst::S(i)).context("scratch")?;
        self.cur_fx.set(fp);
        self.pass_pso(self.ps_gen.get(None), &[], &dst, (self.w, self.h), &Params::full());
        Ok(())
    }

    pub fn masked(&self, src: usize, mask: usize, opacity: f32, blend: u8) -> Result<()> {
        let a = self.scratch_view(src).context("scratch")?;
        let m = self.scratch_view(mask).context("scratch")?;
        let mut p = Params::full();
        p.ext[0] = opacity;
        self.pass_pso(self.ps_mask.get(Some(blend as usize)), &[&a, &m], &self.out.tex, (self.w, self.h), &p);
        Ok(())
    }

    pub fn copy_out(&mut self, i: usize) -> Result<()> {
        self.clear_scratch(i)?;
        let src = self.out.tex.clone();
        let dst = self.dst_tex(Dst::S(i)).context("scratch")?;
        self.pass_pso(self.ps_layer.get(None), &[&src], &dst, (self.w, self.h), &Params::full());
        Ok(())
    }

    fn fx_shader(&mut self, def: &FxDef) -> Option<PipeSet> {
        let key = (def.name.clone(), def.stamp);
        if let Some((_, ps)) = self.shaders.iter().find(|(k, _)| *k == key) {
            return ps.clone();
        }
        self.shaders.retain(|(k, _)| k.0 != def.name);
        let ps = compile(&def.hlsl, "ps_fx", "ps_4_0").and_then(|msl_bytes| {
            let msl = String::from_utf8(msl_bytes).context("utf8 msl")?;
            let lib = compile_library_raw(&self.dev, &msl)?;
            PipeSet::new(&self.dev, &self.builtin_lib, &lib, "ps_fx", FMT_BGRA8)
        });
        let ps = match ps {
            Ok(ps) => {
                crate::effects::set_error(&def.name, None);
                Some(ps)
            }
            Err(e) => {
                crate::effects::set_error(&def.name, Some(format!("{e:#}")));
                None
            }
        };
        self.shaders.push((key, ps.clone()));
        ps
    }

    pub fn effect(&mut self, def: &FxDef, values: &[f32], time: f32, src: usize, other: usize) -> Result<usize> {
        let Some(ps) = self.fx_shader(def) else { return Ok(src) };
        let factor = def.downscale.map_or(1, |(pi, px)| {
            let v = values.get(pi).copied().unwrap_or(0.0) * self.h as f32 / 1080.0;
            if v >= px * 2.0 { 4 } else if v >= px { 2 } else { 1 }
        });
        if factor > 1 && self.w / factor >= 16 && self.h / factor >= 16 {
            return self.effect_small(def, &ps, values, time, src, other, factor);
        }
        let (mut a, mut b) = (src, other);
        let (gp, pad) = self.fx_geom(src);
        let (_, _, tw, th) = self.geom(src);
        let spare = if src >= PAD0 { PAD_ORIG } else { ORIG_SCRATCH };
        let mut orig: Option<(usize, TexView)> = None;
        for pass in 0..def.passes {
            self.clear_scratch(b)?;
            let mut fp = FxParams { info: [self.w as f32, self.h as f32, time, 0.0], pass: [pass as f32, 0.0, 0.0, 0.0], pad, ..Default::default() };
            for (i, v) in values.iter().take(16).enumerate() {
                fp.p[i] = *v;
            }
            let srv = self.scratch_view(a).context("scratch")?;
            let dst = self.dst_tex(Dst::S(b)).context("scratch")?;
            self.cur_fx.set(fp);
            if def.passes > 2 && pass == 0 {
                self.copy_scratch(src, spare)?;
                orig = self.scratch_view(spare).map(|v| (spare, v));
            }
            match &orig {
                Some((_, ov)) => self.pass_pso(ps.get(None), &[&srv, ov], &dst, (tw, th), &gp),
                None => self.pass_pso(ps.get(None), &[&srv, &srv], &dst, (tw, th), &gp),
            }
            std::mem::swap(&mut a, &mut b);
        }
        Ok(a)
    }

    #[allow(clippy::too_many_arguments)]
    fn effect_small(&mut self, def: &FxDef, ps: &PipeSet, values: &[f32], time: f32, src: usize, other: usize, f: u32) -> Result<usize> {
        let (_, _, tw, th) = self.geom(src);
        let (gp, pad) = self.fx_geom(src);
        let (sw, sh) = (tw / f, th / f);
        let key = (f, tw, th);
        if !self.small.iter().any(|(k, _)| *k == key) {
            let t0 = make_target(&self.dev, sw, sh, FMT_BGRA8)?;
            let t1 = make_target(&self.dev, sw, sh, FMT_BGRA8)?;
            if self.small.len() >= 6 {
                self.small.remove(0);
            }
            self.small.push((key, [t0, t1]));
        }
        let k = self.small.iter().position(|(x, _)| *x == key).unwrap();
        let mut input = self.scratch_view(src).context("scratch")?;
        let mut cur = 0usize;
        let (fw, fh) = (self.w as f32 / f as f32, self.h as f32 / f as f32);
        for pass in 0..def.passes {
            let mut fp = FxParams { info: [fw, fh, time, 0.0], pass: [pass as f32, 0.0, 0.0, 0.0], pad, ..Default::default() };
            for (i, v) in values.iter().take(16).enumerate() {
                fp.p[i] = *v;
            }
            let dst = self.small[k].1[cur].tex.clone();
            self.clear_tex(&dst, 0.0, 0.0, 0.0, 0.0);
            self.cur_fx.set(fp);
            self.pass_pso(ps.get(None), &[&input, &input], &dst, (sw, sh), &gp);
            input = dst;
            cur = 1 - cur;
        }
        self.clear_scratch(other)?;
        let dst = self.dst_tex(Dst::S(other)).context("scratch")?;
        self.pass_pso(self.ps_layer.get(Some(0)), &[&input], &dst, (tw, th), &Params::full());
        Ok(other)
    }

    pub fn transition(&mut self, def: &FxDef, values: &[f32], progress: f32, sa: usize, sb: usize) -> Result<bool> {
        let Some(ps) = self.fx_shader(def) else { return Ok(false) };
        let mut fp = FxParams { info: [self.w as f32, self.h as f32, 0.0, progress], ..Default::default() };
        for (i, v) in values.iter().take(16).enumerate() {
            fp.p[i] = *v;
        }
        let a = self.scratch_view(sa).context("scratch")?;
        let b = self.scratch_view(sb).context("scratch")?;
        self.cur_fx.set(fp);
        self.pass_pso(ps.get(Some(0)), &[&a, &b], &self.out.tex, (self.w, self.h), &Params::full());
        Ok(true)
    }

    fn pass_pso(&self, pso: &MtlObj, srcs: &[&TexView], dst: &MtlObj, size: (u32, u32), p: &Params) {
        let t0 = srcs.first().map_or(std::ptr::null_mut(), |t| t.as_ptr());
        let t1 = srcs.get(1).map_or(std::ptr::null_mut(), |t| t.as_ptr());
        let fp = self.cur_fx.get();
        let mut slot = self.cmd_buf.get();
        unsafe {
            mcut_mtl_draw_pass(
                self.dev.queue.as_ptr(),
                &mut slot,
                pso.as_ptr(),
                self.smp.as_ptr(),
                dst.as_ptr(),
                size.0,
                size.1,
                t0,
                t1,
                p as *const Params as *const c_void,
                std::mem::size_of::<Params>(),
                &fp as *const FxParams as *const c_void,
                std::mem::size_of::<FxParams>(),
            );
        }
        self.cmd_buf.set(slot);
    }

    pub fn read_bgra(&self, out: &mut Vec<u8>) -> Result<()> {
        out.resize((self.w * self.h * 4) as usize, 0);
        let mut slot = self.cmd_buf.get();
        unsafe {
            mcut_mtl_flush_and_read(
                self.dev.queue.as_ptr(),
                &mut slot,
                self.out.tex.as_ptr(),
                self.out.w,
                self.out.h,
                4,
                out.as_mut_ptr(),
                out.len(),
            );
        }
        self.cmd_buf.set(slot);
        Ok(())
    }

    pub fn read_nv12(&mut self, out: &mut [u8]) -> Result<()> {
        let (w, h) = (self.w, self.h);
        if self.nv12.is_none() {
            self.nv12 = Some((make_target(&self.dev, w, h, FMT_R8)?, make_target(&self.dev, w / 2, h / 2, FMT_RG8)?));
        }
        let (ty, tuv) = self.nv12.as_ref().unwrap();
        let src = self.out.tex.clone();
        let full = Params::full();
        self.pass_pso(&self.ps_y, &[&src], &ty.tex, (w, h), &full);
        self.pass_pso(&self.ps_uv, &[&src], &tuv.tex, (w / 2, h / 2), &full);
        let (yb, uvb) = out.split_at_mut((w * h) as usize);
        let mut slot = self.cmd_buf.get();
        unsafe {
            mcut_mtl_flush_and_read(self.dev.queue.as_ptr(), &mut slot, ty.tex.as_ptr(), ty.w, ty.h, 1, yb.as_mut_ptr(), yb.len());
            mcut_mtl_flush_and_read(
                self.dev.queue.as_ptr(),
                &mut slot,
                tuv.tex.as_ptr(),
                tuv.w,
                tuv.h,
                2,
                uvb.as_mut_ptr(),
                (w * (h / 2)) as usize,
            );
        }
        self.cmd_buf.set(slot);
        Ok(())
    }

    pub fn texture(&self, data: &[u8], w: u32, h: u32) -> Result<Tex> {
        if w == 0 || h == 0 || data.len() < (w * h * 4) as usize {
            bail!("empty picture");
        }
        let t = make_tex(&self.dev, w, h, FMT_BGRA8)?;
        unsafe {
            mcut_mtl_upload_texture(t.tex.as_ptr(), data.as_ptr(), w, h, w * 4);
        }
        Ok(t)
    }

    pub fn upload(&self, slot: &mut Option<Tex>, data: &[u8], w: u32, h: u32) -> Result<()> {
        if w == 0 || h == 0 || data.len() < (w * h * 4) as usize {
            bail!("empty picture");
        }
        // Flush any pending draws that might still reference the old texture contents.
        let mut cb = self.cmd_buf.get();
        if !cb.is_null() {
            unsafe { mcut_mtl_flush(&mut cb) };
            self.cmd_buf.set(std::ptr::null_mut());
        }
        if !slot.as_ref().is_some_and(|t| t.w == w && t.h == h && t.fmt == FMT_BGRA8) {
            *slot = Some(make_tex(&self.dev, w, h, FMT_BGRA8)?);
        }
        let t = slot.as_ref().unwrap();
        unsafe {
            mcut_mtl_upload_texture(t.tex.as_ptr(), data.as_ptr(), w, h, w * 4);
        }
        Ok(())
    }

    pub fn copy_in(&self, slot: &mut Option<Tex>, src: &MtlObj, sub: u32) -> Result<()> {
        let mut cb = self.cmd_buf.get();
        if !cb.is_null() {
            unsafe { mcut_mtl_flush(&mut cb) };
            self.cmd_buf.set(std::ptr::null_mut());
        }
        copy_slice(&self.dev, slot, src, sub)
    }
}

pub fn copy_slice(dev: &MetalDevice, slot: &mut Option<Tex>, src: &MtlObj, _sub: u32) -> Result<()> {
    let (mut w, mut h, mut fmt) = (0u32, 0u32, 0u32);
    unsafe { mcut_mtl_tex_info(src.as_ptr(), &mut w, &mut h, &mut fmt) };
    if w == 0 || h == 0 {
        bail!("empty GPU texture");
    }
    if !slot.as_ref().is_some_and(|t| t.w == w && t.h == h && t.fmt == fmt) {
        *slot = Some(make_tex(dev, w, h, fmt)?);
    }
    let t = slot.as_ref().unwrap();
    unsafe { mcut_mtl_copy_texture(dev.queue.as_ptr(), src.as_ptr(), t.tex.as_ptr()) };
    Ok(())
}

pub fn rect_quad(r: (i32, i32, i32, i32)) -> [[f32; 2]; 4] {
    let (x0, y0, x1, y1) = (r.0 as f32, r.1 as f32, (r.0 + r.2) as f32, (r.1 + r.3) as f32);
    [[x0, y0], [x1, y0], [x0, y1], [x1, y1]]
}

fn make_tex(dev: &MetalDevice, w: u32, h: u32, fmt: u32) -> Result<Tex> {
    let tex = unsafe { MtlObj::from_retained(mcut_mtl_new_texture(dev.dev.as_ptr(), w.max(1), h.max(1), fmt, false)) }
        .context("Metal texture")?;
    let srv = tex.clone();
    Ok(Tex { tex, srv, w: w.max(1), h: h.max(1), fmt })
}

fn make_target(dev: &MetalDevice, w: u32, h: u32, fmt: u32) -> Result<Target> {
    let (w, h) = (w.max(1), h.max(1));
    let tex = unsafe { MtlObj::from_retained(mcut_mtl_new_texture(dev.dev.as_ptr(), w, h, fmt, true)) }
        .context("Metal render target")?;
    Ok(Target { tex, w, h })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metal_compiles_every_builtin_effect_and_transition() {
        let dev = default_device().expect("Metal GPU device");
        let _p = Painter::new(&dev, 128, 72).expect("Metal Painter");
        let defs = crate::effects::all();
        let mut tested = 0usize;
        let mut failures = Vec::new();
        for def in &defs {
            if def.kind.is_audio() {
                continue;
            }
            tested += 1;
            if let Err(e) = compile(&def.hlsl, "ps_fx", "ps_4_0") {
                failures.push(format!("=== {} ===\n{e}\n", def.name));
            }
        }
        assert!(tested > 50, "expected >50 built-in video effects/transitions, got {tested}");
        assert!(
            failures.is_empty(),
            "{} of {tested} shaders failed Metal compilation:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    #[test]
    fn metal_renders_solid_layer_effect_transition_and_nv12() {
        let dev = default_device().expect("Metal GPU device");
        let mut p = Painter::new(&dev, 64, 64).expect("Metal Painter");
        let _lock = p.lock();

        // 1. Solid generator (red = 1, 0, 0) into scratch 0, draw to output
        p.clear();
        p.generate(&[0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0], 0).unwrap();
        let s0 = p.scratch_view(0).unwrap();
        p.draw_quad(&s0, rect_quad((0, 0, 64, 64)), Adjust::NONE, 0, Dst::Out);

        let mut bgra = Vec::new();
        p.read_bgra(&mut bgra).unwrap();
        let mid = (32 * 64 + 32) * 4;
        // BGRA: B=0, G=0, R=255, A=255
        assert!(bgra[mid] < 5 && bgra[mid + 1] < 5 && bgra[mid + 2] > 250 && bgra[mid + 3] > 250, "got {:?}", &bgra[mid..mid + 4]);

        // 2. Run a multi-pass effect (Gaussian Blur) on a white square
        p.generate(&[1.0, 1.0, 1.0, 1.0, 0.5, 0.5, 0.0, 0.0], 0).unwrap();
        let blur = crate::effects::get("Gaussian Blur").expect("Gaussian Blur");
        let res = p.effect(&blur, &[8.0], 0.0, 0, 1).unwrap();
        let sr = p.scratch_view(res).unwrap();
        p.clear();
        p.draw_quad(&sr, rect_quad((0, 0, 64, 64)), Adjust::NONE, 0, Dst::Out);
        p.read_bgra(&mut bgra).unwrap();
        // Center is bright, edge is softened (non-zero glow near border)
        assert!(bgra[mid + 2] > 200);

        // 3. Run Cross Dissolve transition at progress = 0.5 between red and blue
        p.generate(&[0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0], 2).unwrap();
        p.generate(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0], 3).unwrap();
        let dissolve = crate::effects::get("Cross Dissolve").expect("Cross Dissolve");
        p.clear();
        assert!(p.transition(&dissolve, &[], 0.5, 2, 3).unwrap());
        p.read_bgra(&mut bgra).unwrap();
        // Expect purple (~128 B, ~0 G, ~128 R)
        assert!((bgra[mid] as i32 - 128).abs() < 12 && (bgra[mid + 2] as i32 - 128).abs() < 12, "dissolve got {:?}", &bgra[mid..mid + 4]);

        // 4. NV12 readback
        let mut nv12 = vec![0u8; 64 * 64 * 3 / 2];
        p.read_nv12(&mut nv12).unwrap();
        assert!(nv12[32 * 64 + 32] > 16 && nv12[32 * 64 + 32] < 235);
    }
}
