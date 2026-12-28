//! GPU compositing on the shared D3D11 device (the one the video decoders write into),
//! so a GPU-decoded frame goes from the decoder to the finished picture without leaving
//! the graphics chip. Only the result is copied back: BGRA for the preview, or NV12
//! (converted by a shader) for the encoder.
//!
//! Every draw is one pixel-shader pass over a textured quad (`Painter::pass`). The
//! built-in passes are compiled from HLSL at start-up with the system's
//! `d3dcompiler_47.dll`. Effects and transitions (`effects.rs`) are compiled the first
//! time they're used (and again when their file changes) and run over frame-sized
//! scratch textures: a clip with effects is drawn into scratch 0, each effect pass
//! ping-pongs between scratch 0 and 1, and the result is placed with its Motion and
//! blend mode. A transition draws its two clips into scratch 2 and 3 and combines them.
//!
//! The device is shared between threads (preview, export, decoders). Its calls are
//! serialised by D3D11's multithread protection; a `Lock` additionally keeps one
//! thread's run of state changes and draws from interleaving with another's.

use anyhow::{Context, Result, bail};
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{Interface, PCSTR};

use std::sync::{Arc, Mutex, OnceLock};

use crate::effects::FxDef;

/// The built-in shaders. `q01` / `q23` are the quad's corners in clip space (top-left,
/// top-right, bottom-left, bottom-right; worked out on the CPU), `uvr` picks the source
/// area, `adj` = brightness, contrast, gain, saturation and `ext.x` = opacity. Textures
/// are premultiplied (video frames are opaque).
/// Scratch picture holding an effect's original (B(uv) in its later passes).
const ORIG_SCRATCH: usize = 6;
/// Scratch indices from here up are the padded effect canvases (`set_pad`): the frame
/// with a transparent margin around it, so glows and shadows can spill past the layer.
pub const PAD0: usize = 100;
pub const PAD1: usize = 101;
const PAD_ORIG: usize = 102;

const HLSL: &str = r#"
cbuffer P : register(b0) {
    float4 q01;
    float4 q23;
    float4 uvr;
    float4 adj;
    float4 ext;
};
Texture2D tex0 : register(t0);
Texture2D tex1 : register(t1);
SamplerState smp : register(s0);
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

V vs_main(uint id : SV_VertexID) {
    float2 k = float2(id & 1, id >> 1);
    float2 c[4] = { q01.xy, q01.zw, q23.xy, q23.zw };
    V o;
    o.pos = float4(c[id], 0, 1);
    o.uv = lerp(uvr.xy, uvr.zw, k);
    return o;
}

float4 ps_layer(V i) : SV_Target {
    float4 c = tex0.Sample(smp, i.uv);
    float3 rgb = c.rgb / max(c.a, 1e-4);
    float l = dot(rgb, float3(0.2109, 0.7148, 0.0742));
    rgb = l + (rgb - l) * adj.w;
    rgb = saturate(((rgb - 0.5) * adj.y + 0.5 + adj.x * 0.5) * adj.z);
    float a = c.a * ext.x;
    return float4(rgb * a, a);
}

// Solids and shapes: g_info.xy = frame size; g_p[0] = shape, r, g, b;
// g_p[1] = width, height (fractions of the frame), softness (fraction of the short
// side), roundness (fraction of the half size).
cbuffer G : register(b1) { float4 g_info; float4 g_pass; float4 g_p[4]; };
float4 ps_gen(V i) : SV_Target {
    float2 size = g_info.xy;
    float4 col = float4(g_p[0].yzw, 1);
    if (g_p[0].x < 0.5) return col;
    float2 px = i.uv * size - size * 0.5;
    float2 hs = max(g_p[1].xy * size * 0.5, 0.5);
    float soft = max(g_p[1].z * min(size.x, size.y), 0.75);
    float d;
    if (g_p[0].x < 1.5) {
        float r = g_p[1].w * min(hs.x, hs.y);
        float2 q = abs(px) - hs + r;
        d = length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
    } else {
        d = (length(px / hs) - 1.0) * min(hs.x, hs.y);
    }
    return col * saturate(0.5 - d / soft);
}

// tex0 shown only where tex1 has alpha (blur areas), at opacity ext.x.
float4 ps_mask(V i) : SV_Target {
    return tex0.Sample(smp, i.uv) * tex1.Sample(smp, i.uv).a * ext.x;
}

// BT.709 limited range, same numbers as the CPU converter.
float4 ps_y(V i) : SV_Target {
    float3 c = tex0.Sample(smp, i.uv).rgb;
    return dot(c, float3(0.18359, 0.61328, 0.0625)) + 16.0 / 255.0;
}

// One output pixel per 2x2 block: sampling the block's centre with the linear filter
// averages its four pixels.
float4 ps_uv(V i) : SV_Target {
    float3 c = tex0.Sample(smp, i.uv).rgb;
    float u = dot(c, float3(-0.10156, -0.33984, 0.4375)) + 0.5;
    float v = dot(c, float3(0.4375, -0.39844, -0.03906)) + 0.5;
    return float4(u, v, 0, 1);
}
"#;

/// Compile one HLSL entry point (`target` like "ps_4_0"). Each is compiled once (it can
/// take a second): whoever needs it while that's going on waits for it.
pub fn compile(src: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    type Slot = Arc<OnceLock<std::result::Result<Vec<u8>, String>>>;
    static DONE: Mutex<Vec<((String, String), Slot)>> = Mutex::new(Vec::new());
    let slot = {
        let mut d = DONE.lock().unwrap();
        match d.iter().find(|x| x.0.0 == src && x.0.1 == entry) {
            Some(x) => x.1.clone(),
            None => {
                // (edited effects leave old versions behind)
                if d.len() > 400 {
                    d.remove(0);
                }
                let s = Slot::default();
                d.push(((src.to_string(), entry.to_string()), s.clone()));
                s
            }
        }
    };
    slot.get_or_init(|| compile_now(src, entry, target).map_err(|e| format!("{e:#}"))).clone().map_err(anyhow::Error::msg)
}

fn compile_now(src: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    let entry_c = format!("{entry}\0");
    let target_c = format!("{target}\0");
    unsafe {
        let mut code = None;
        let mut err = None;
        let r = D3DCompile(
            src.as_ptr() as *const _,
            src.len(),
            PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            PCSTR(entry_c.as_ptr()),
            PCSTR(target_c.as_ptr()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut err),
        );
        if r.is_err() {
            let msg = err.map(|b: ID3DBlob| blob_bytes(&b)).map(|v| String::from_utf8_lossy(&v).trim().to_string()).unwrap_or_default();
            bail!("{msg}");
        }
        Ok(blob_bytes(&code.context("no shader code")?))
    }
}

fn blob_bytes(b: &ID3DBlob) -> Vec<u8> {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec() }
}

/// A texture the shaders can read.
pub struct Tex {
    pub tex: ID3D11Texture2D,
    pub srv: ID3D11ShaderResourceView,
    pub w: u32,
    pub h: u32,
    pub fmt: DXGI_FORMAT,
}

struct Target {
    tex: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    srv: Option<ID3D11ShaderResourceView>,
    stage: ID3D11Texture2D,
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
        Params { q01: [-1.0, 1.0, 1.0, 1.0], q23: [-1.0, -1.0, 1.0, -1.0], uvr: [0.0, 0.0, 1.0, 1.0], adj: [0.0, 1.0, 1.0, 1.0], ext: [1.0, 0.0, 0.0, 0.0] }
    }
}

/// Constants for effect and transition shaders (see `effects::PRELUDE`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FxParams {
    info: [f32; 4],
    pass: [f32; 4],
    p: [f32; 16],
    /// Padded canvas: frame uv -> texture uv is `uv * (1 + zw) + xy` (zeros: none).
    pad: [f32; 4],
}

/// Where a draw goes: the output picture or a scratch texture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dst {
    Out,
    S(usize),
}

/// Holds the device's multithread lock until dropped.
pub struct Lock(ID3D11Multithread);

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe { self.0.Leave() };
    }
}

/// Colour settings for one layer.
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

pub struct Painter {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    mt: ID3D11Multithread,
    vs: ID3D11VertexShader,
    ps_layer: ID3D11PixelShader,
    ps_y: ID3D11PixelShader,
    ps_uv: ID3D11PixelShader,
    ps_gen: ID3D11PixelShader,
    ps_mask: ID3D11PixelShader,
    smp: ID3D11SamplerState,
    /// Normal (premultiplied over), Lighten, Add, Multiply, Screen.
    blends: Vec<ID3D11BlendState>,
    rs: ID3D11RasterizerState,
    cb: ID3D11Buffer,
    fxcb: ID3D11Buffer,
    out: Target,
    nv12: Option<(Target, Target)>,
    scratch: Vec<Target>,
    /// Reduced-size scratch pairs for `@downscale` effects, by factor.
    small: Vec<((u32, u32, u32), [Target; 2])>,
    /// Padded effect canvases (`PAD0`..) and their margin (pixels per side).
    padded: Vec<Target>,
    pad: (u32, u32),
    /// Compiled effect shaders by (name, stamp); failures are kept so they aren't retried.
    shaders: Vec<((String, u64), Option<ID3D11PixelShader>)>,
    pub w: u32,
    pub h: u32,
}

impl Painter {
    /// A painter with a `w` x `h` output picture. Needs feature level 10 or better.
    pub fn new(dev: &ID3D11Device, w: u32, h: u32) -> Result<Self> {
        unsafe {
            if dev.GetFeatureLevel().0 < D3D_FEATURE_LEVEL_10_0.0 {
                bail!("graphics chip too old for GPU compositing");
            }
            let ctx = dev.GetImmediateContext()?;
            let mt: ID3D11Multithread = ctx.cast()?;
            let mk_ps = |entry: &str| -> Result<ID3D11PixelShader> {
                let code = compile(HLSL, entry, "ps_4_0")?;
                let mut ps = None;
                dev.CreatePixelShader(&code, None, Some(&mut ps))?;
                ps.context("pixel shader")
            };
            let code = compile(HLSL, "vs_main", "vs_4_0")?;
            let mut vs = None;
            dev.CreateVertexShader(&code, None, Some(&mut vs))?;
            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut smp = None;
            dev.CreateSamplerState(&sd, Some(&mut smp))?;
            let mut blends = Vec::new();
            for (src, dst, op) in [
                (D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_OP_ADD),
                (D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_MAX),
                (D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD),
                (D3D11_BLEND_DEST_COLOR, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_OP_ADD),
                (D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_COLOR, D3D11_BLEND_OP_ADD),
            ] {
                let mut bd = D3D11_BLEND_DESC::default();
                bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                    BlendEnable: true.into(),
                    SrcBlend: src,
                    DestBlend: dst,
                    BlendOp: op,
                    SrcBlendAlpha: D3D11_BLEND_ONE,
                    DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                    BlendOpAlpha: D3D11_BLEND_OP_ADD,
                    RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
                };
                let mut b = None;
                dev.CreateBlendState(&bd, Some(&mut b))?;
                blends.push(b.context("blend")?);
            }
            let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
            let mut rs = None;
            dev.CreateRasterizerState(&rd, Some(&mut rs))?;
            let cbd = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<Params>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let mut cb = None;
            dev.CreateBuffer(&cbd, None, Some(&mut cb))?;
            let fxd = D3D11_BUFFER_DESC { ByteWidth: std::mem::size_of::<FxParams>() as u32, ..cbd };
            let mut fxcb = None;
            dev.CreateBuffer(&fxd, None, Some(&mut fxcb))?;
            let out = target(dev, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, true)?;
            Ok(Painter {
                dev: dev.clone(),
                ctx,
                mt,
                vs: vs.context("vertex shader")?,
                ps_layer: mk_ps("ps_layer")?,
                ps_y: mk_ps("ps_y")?,
                ps_uv: mk_ps("ps_uv")?,
                ps_gen: mk_ps("ps_gen")?,
                ps_mask: mk_ps("ps_mask")?,
                smp: smp.context("sampler")?,
                blends,
                rs: rs.context("rasterizer")?,
                cb: cb.context("constants")?,
                fxcb: fxcb.context("effect constants")?,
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
    }

    /// Take the device for a run of drawing.
    pub fn lock(&self) -> Lock {
        unsafe { self.mt.Enter() };
        Lock(self.mt.clone())
    }

    /// Start a frame: black, opaque.
    pub fn clear(&self) {
        unsafe { self.ctx.ClearRenderTargetView(&self.out.rtv, &[0.0, 0.0, 0.0, 1.0]) };
    }

    /// Draw `src` onto the corners `q` (pixels: top-left, top-right, bottom-left,
    /// bottom-right) of `dst` with blend mode `blend` (`effects::BLEND_KEYS`).
    pub fn draw_quad(&self, src: &ID3D11ShaderResourceView, q: [[f32; 2]; 4], a: Adjust, blend: u8, dst: Dst) {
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
        let Some(rtv) = self.rtv(dst) else { return };
        self.pass(&self.ps_layer, &[src], &rtv, (tw, th), &p, Some(blend as usize));
    }

    fn tgt(&self, i: usize) -> Option<&Target> {
        if i >= PAD0 { self.padded.get(i - PAD0) } else { self.scratch.get(i) }
    }

    fn rtv(&self, d: Dst) -> Option<ID3D11RenderTargetView> {
        match d {
            Dst::Out => Some(self.out.rtv.clone()),
            Dst::S(i) => self.tgt(i).map(|t| t.rtv.clone()),
        }
    }

    /// Margin for the padded canvases (`PAD0`, `PAD1`), pixels per side.
    pub fn set_pad(&mut self, px: u32, py: u32) {
        self.pad = (px, py);
    }

    /// Scratch `i`'s frame offset (margin) and texture size.
    fn geom(&self, i: usize) -> (f32, f32, u32, u32) {
        if i >= PAD0 {
            (self.pad.0 as f32, self.pad.1 as f32, self.w + 2 * self.pad.0, self.h + 2 * self.pad.1)
        } else {
            (0.0, 0.0, self.w, self.h)
        }
    }

    /// Make sure scratch texture `i` exists (at its size) and clear it to transparent.
    pub fn clear_scratch(&mut self, i: usize) -> Result<()> {
        if i >= PAD0 {
            let (_, _, tw, th) = self.geom(i);
            let k = i - PAD0;
            if self.padded.get(k).is_some_and(|t| t.w != tw || t.h != th) {
                self.padded.truncate(k);
            }
            while self.padded.len() <= k {
                self.padded.push(target(&self.dev, tw, th, DXGI_FORMAT_B8G8R8A8_UNORM, true)?);
            }
            unsafe { self.ctx.ClearRenderTargetView(&self.padded[k].rtv, &[0.0, 0.0, 0.0, 0.0]) };
            return Ok(());
        }
        while self.scratch.len() <= i {
            self.scratch.push(target(&self.dev, self.w, self.h, DXGI_FORMAT_B8G8R8A8_UNORM, true)?);
        }
        unsafe { self.ctx.ClearRenderTargetView(&self.scratch[i].rtv, &[0.0, 0.0, 0.0, 0.0]) };
        Ok(())
    }

    /// Copy scratch `from` into scratch `to`.
    pub fn copy_scratch(&mut self, from: usize, to: usize) -> Result<()> {
        self.clear_scratch(to)?;
        let src = self.scratch_view(from).context("scratch")?;
        let rtv = self.rtv(Dst::S(to)).context("scratch")?;
        let (_, _, tw, th) = self.geom(to);
        self.pass(&self.ps_layer, &[&src], &rtv, (tw, th), &Params::full(), None);
        Ok(())
    }

    /// The output picture as a texture (for adjustment layers).
    pub fn out_view(&self) -> Option<ID3D11ShaderResourceView> {
        self.out.srv.clone()
    }

    pub fn scratch_view(&self, i: usize) -> Option<ID3D11ShaderResourceView> {
        self.tgt(i).and_then(|t| t.srv.clone())
    }

    /// Pass constants for an effect on scratch `i`: the pixel shader gets frame uv
    /// (past 0..1 in a padded canvas's margin), and `A()` maps it back.
    fn fx_geom(&self, i: usize) -> (Params, [f32; 4]) {
        let (ox, oy, tw, th) = self.geom(i);
        let (w, h) = (self.w as f32, self.h as f32);
        let mut p = Params::full();
        p.uvr = [-ox / w, -oy / h, 1.0 + ox / w, 1.0 + oy / h];
        (p, [ox / tw as f32, oy / th as f32, w / tw as f32 - 1.0, h / th as f32 - 1.0])
    }

    /// Draw a solid / shape (`vals` as in `ps_gen`) into scratch `i`.
    pub fn generate(&mut self, vals: &[f32; 8], i: usize) -> Result<()> {
        self.clear_scratch(i)?;
        let mut fp = FxParams { info: [self.w as f32, self.h as f32, 0.0, 0.0], ..Default::default() };
        fp.p[..8].copy_from_slice(vals);
        let rtv = self.rtv(Dst::S(i)).context("scratch")?;
        self.set_fx(&fp);
        let ps = self.ps_gen.clone();
        self.pass(&ps, &[], &rtv, (self.w, self.h), &Params::full(), None);
        Ok(())
    }

    /// Draw scratch `src` over the output where scratch `mask` is opaque.
    pub fn masked(&self, src: usize, mask: usize, opacity: f32, blend: u8) -> Result<()> {
        let a = self.scratch_view(src).context("scratch")?;
        let m = self.scratch_view(mask).context("scratch")?;
        let mut p = Params::full();
        p.ext[0] = opacity;
        self.pass(&self.ps_mask, &[&a, &m], &self.out.rtv, (self.w, self.h), &p, Some(blend as usize));
        Ok(())
    }

    /// Copy the output picture into scratch `i`.
    pub fn copy_out(&mut self, i: usize) -> Result<()> {
        self.clear_scratch(i)?;
        let src = self.out.srv.clone().context("output view")?;
        let rtv = self.rtv(Dst::S(i)).context("scratch")?;
        self.pass(&self.ps_layer, &[&src], &rtv, (self.w, self.h), &Params::full(), None);
        Ok(())
    }

    /// The compiled shader for an effect definition (compiled now if needed).
    fn fx_shader(&mut self, def: &FxDef) -> Option<ID3D11PixelShader> {
        let key = (def.name.clone(), def.stamp);
        if let Some((_, ps)) = self.shaders.iter().find(|(k, _)| *k == key) {
            return ps.clone();
        }
        self.shaders.retain(|(k, _)| k.0 != def.name);
        let ps = compile(&def.hlsl, "ps_fx", "ps_4_0").and_then(|code| unsafe {
            let mut ps = None;
            self.dev.CreatePixelShader(&code, None, Some(&mut ps))?;
            ps.context("pixel shader")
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

    /// Run every pass of effect `def` on scratch `src`, ping-ponging with scratch
    /// `other`. Returns the scratch index holding the result.
    pub fn effect(&mut self, def: &FxDef, values: &[f32], time: f32, src: usize, other: usize) -> Result<usize> {
        let Some(ps) = self.fx_shader(def) else { return Ok(src) };
        // Blurs and the like run at 1/2 or 1/4 size once they're wide enough.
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
        // Later passes can read the original picture as B(uv) (multi-pass effects only:
        // the first pass's input is the original, and the result goes elsewhere).
        let mut orig: Option<(usize, ID3D11ShaderResourceView)> = None;
        for pass in 0..def.passes {
            self.clear_scratch(b)?;
            let mut fp = FxParams { info: [self.w as f32, self.h as f32, time, 0.0], pass: [pass as f32, 0.0, 0.0, 0.0], pad, ..Default::default() };
            for (i, v) in values.iter().take(16).enumerate() {
                fp.p[i] = *v;
            }
            let srv = self.scratch_view(a).context("scratch")?;
            let rtv = self.rtv(Dst::S(b)).context("scratch")?;
            self.set_fx(&fp);
            if def.passes > 2 && pass == 0 {
                // Keep the original safe from the ping-pong: copy it to a spare scratch.
                self.copy_scratch(src, spare)?;
                orig = self.scratch_view(spare).map(|v| (spare, v));
            }
            match &orig {
                Some((_, ov)) => self.pass(&ps, &[&srv, ov], &rtv, (tw, th), &gp, None),
                None => self.pass(&ps, &[&srv, &srv], &rtv, (tw, th), &gp, None),
            }
            std::mem::swap(&mut a, &mut b);
        }
        Ok(a)
    }

    #[allow(clippy::too_many_arguments)]
    fn effect_small(&mut self, def: &FxDef, ps: &ID3D11PixelShader, values: &[f32], time: f32, src: usize, other: usize, f: u32) -> Result<usize> {
        let (_, _, tw, th) = self.geom(src);
        let (gp, pad) = self.fx_geom(src);
        let (sw, sh) = (tw / f, th / f);
        let key = (f, tw, th);
        if !self.small.iter().any(|(k, _)| *k == key) {
            let t0 = target(&self.dev, sw, sh, DXGI_FORMAT_B8G8R8A8_UNORM, true)?;
            let t1 = target(&self.dev, sw, sh, DXGI_FORMAT_B8G8R8A8_UNORM, true)?;
            if self.small.len() >= 6 {
                self.small.remove(0);
            }
            self.small.push((key, [t0, t1]));
        }
        let k = self.small.iter().position(|(x, _)| *x == key).unwrap();
        let mut input = self.scratch_view(src).context("scratch")?;
        let mut cur = 0usize;
        // (Frame size at this scale, for SIZE / PX / REF; the texture may be padded.)
        let (fw, fh) = (self.w as f32 / f as f32, self.h as f32 / f as f32);
        for pass in 0..def.passes {
            let mut fp = FxParams { info: [fw, fh, time, 0.0], pass: [pass as f32, 0.0, 0.0, 0.0], pad, ..Default::default() };
            for (i, v) in values.iter().take(16).enumerate() {
                fp.p[i] = *v;
            }
            let rtv = self.small[k].1[cur].rtv.clone();
            unsafe { self.ctx.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 0.0]) };
            self.set_fx(&fp);
            self.pass(ps, &[&input], &rtv, (sw, sh), &gp, None);
            input = self.small[k].1[cur].srv.clone().context("scratch")?;
            cur = 1 - cur;
        }
        // Back to full size (bilinear) for whatever comes next.
        self.clear_scratch(other)?;
        let rtv = self.rtv(Dst::S(other)).context("scratch")?;
        self.pass(&self.ps_layer, &[&input], &rtv, (tw, th), &Params::full(), Some(0));
        Ok(other)
    }

    /// Combine scratch `sa` (outgoing) and `sb` (incoming) with transition `def` at
    /// `progress`, over the output picture. False if the shader doesn't compile.
    pub fn transition(&mut self, def: &FxDef, values: &[f32], progress: f32, sa: usize, sb: usize) -> Result<bool> {
        let Some(ps) = self.fx_shader(def) else { return Ok(false) };
        let mut fp = FxParams { info: [self.w as f32, self.h as f32, 0.0, progress], ..Default::default() };
        for (i, v) in values.iter().take(16).enumerate() {
            fp.p[i] = *v;
        }
        let a = self.scratch_view(sa).context("scratch")?;
        let b = self.scratch_view(sb).context("scratch")?;
        self.set_fx(&fp);
        let out = self.out.rtv.clone();
        self.pass(&ps, &[&a, &b], &out, (self.w, self.h), &Params::full(), Some(0));
        Ok(true)
    }

    fn set_fx(&self, fp: &FxParams) {
        unsafe {
            self.ctx.UpdateSubresource(&self.fxcb, 0, None, fp as *const FxParams as *const _, 0, 0);
            self.ctx.PSSetConstantBuffers(1, Some(&[Some(self.fxcb.clone())]));
        }
    }

    fn pass(&self, ps: &ID3D11PixelShader, srcs: &[&ID3D11ShaderResourceView], rtv: &ID3D11RenderTargetView, size: (u32, u32), p: &Params, blend: Option<usize>) {
        unsafe {
            let c = &self.ctx;
            c.UpdateSubresource(&self.cb, 0, None, p as *const Params as *const _, 0, 0);
            c.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size.0 as f32, Height: size.1 as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            c.RSSetViewports(Some(&[vp]));
            c.RSSetState(&self.rs);
            c.OMSetBlendState(blend.and_then(|b| self.blends.get(b)), None, 0xFFFF_FFFF);
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.vs, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            c.PSSetShader(ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            let views: Vec<Option<ID3D11ShaderResourceView>> = srcs.iter().map(|s| Some((*s).clone())).collect();
            c.PSSetShaderResources(0, Some(&views));
            c.Draw(4, 0);
            // Unbind so the textures can be render targets / copy sources next.
            c.PSSetShaderResources(0, Some(&[None, None]));
            c.OMSetRenderTargets(None, None);
        }
    }

    /// Copy the output picture back as BGRA rows (`w * 4` bytes each).
    pub fn read_bgra(&self, out: &mut Vec<u8>) -> Result<()> {
        out.resize((self.w * self.h * 4) as usize, 0);
        read_back(&self.ctx, &self.out, 4, out)
    }

    /// Convert the output picture to NV12 on the GPU and copy that back
    /// (`w * h` luma bytes, then `w * h / 2` interleaved chroma).
    pub fn read_nv12(&mut self, out: &mut [u8]) -> Result<()> {
        let (w, h) = (self.w, self.h);
        if self.nv12.is_none() {
            self.nv12 = Some((target(&self.dev, w, h, DXGI_FORMAT_R8_UNORM, false)?, target(&self.dev, w / 2, h / 2, DXGI_FORMAT_R8G8_UNORM, false)?));
        }
        let (ty, tuv) = self.nv12.as_ref().unwrap();
        let src = self.out.srv.as_ref().context("output view")?;
        let full = Params::full();
        self.pass(&self.ps_y, &[src], &ty.rtv, (w, h), &full, None);
        self.pass(&self.ps_uv, &[src], &tuv.rtv, (w / 2, h / 2), &full, None);
        let (yb, uvb) = out.split_at_mut((w * h) as usize);
        read_back(&self.ctx, ty, 1, yb)?;
        read_back(&self.ctx, tuv, 2, &mut uvb[..(w * (h / 2)) as usize])?;
        Ok(())
    }

    /// A fixed texture from BGRA pixels (premultiplied).
    pub fn texture(&self, data: &[u8], w: u32, h: u32) -> Result<Tex> {
        if w == 0 || h == 0 || data.len() < (w * h * 4) as usize {
            bail!("empty picture");
        }
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as *const _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
        make_tex(&self.dev, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_IMMUTABLE, Some(&init))
    }

    /// Put BGRA pixels in `slot`, reusing its texture when the size matches.
    pub fn upload(&self, slot: &mut Option<Tex>, data: &[u8], w: u32, h: u32) -> Result<()> {
        if w == 0 || h == 0 || data.len() < (w * h * 4) as usize {
            bail!("empty picture");
        }
        if !slot.as_ref().is_some_and(|t| t.w == w && t.h == h && t.fmt == DXGI_FORMAT_B8G8R8A8_UNORM) {
            *slot = Some(make_tex(&self.dev, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, None)?);
        }
        let t = slot.as_ref().unwrap();
        unsafe { self.ctx.UpdateSubresource(&t.tex, 0, None, data.as_ptr() as *const _, w * 4, 0) };
        Ok(())
    }

    /// Copy a decoder's texture (one slice of it) into `slot`, which the shaders can read.
    pub fn copy_in(&self, slot: &mut Option<Tex>, src: &ID3D11Texture2D, sub: u32) -> Result<()> {
        copy_slice(&self.dev, &self.ctx, slot, src, sub)
    }
}

/// `Painter::copy_in` for a thread without a painter.
pub fn copy_slice(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, slot: &mut Option<Tex>, src: &ID3D11Texture2D, sub: u32) -> Result<()> {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe { src.GetDesc(&mut d) };
    let fmt = match d.Format {
        DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8X8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM => d.Format,
        f => bail!("unexpected decoder format {}", f.0),
    };
    if !slot.as_ref().is_some_and(|t| t.w == d.Width && t.h == d.Height && t.fmt == fmt) {
        *slot = Some(make_tex(dev, d.Width, d.Height, fmt, D3D11_USAGE_DEFAULT, None)?);
    }
    let t = slot.as_ref().unwrap();
    unsafe { ctx.CopySubresourceRegion(&t.tex, 0, 0, 0, 0, src, sub, None) };
    Ok(())
}

/// The corners of pixel rect (x, y, w, h).
pub fn rect_quad(r: (i32, i32, i32, i32)) -> [[f32; 2]; 4] {
    let (x0, y0, x1, y1) = (r.0 as f32, r.1 as f32, (r.0 + r.2) as f32, (r.1 + r.3) as f32);
    [[x0, y0], [x1, y0], [x0, y1], [x1, y1]]
}

fn make_tex(dev: &ID3D11Device, w: u32, h: u32, fmt: DXGI_FORMAT, usage: D3D11_USAGE, init: Option<&D3D11_SUBRESOURCE_DATA>) -> Result<Tex> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: fmt,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    unsafe {
        let mut tex = None;
        dev.CreateTexture2D(&d, init.map(|i| i as *const _), Some(&mut tex))?;
        let tex = tex.context("texture")?;
        let mut srv = None;
        dev.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        Ok(Tex { tex, srv: srv.context("texture view")?, w, h, fmt })
    }
}

fn target(dev: &ID3D11Device, w: u32, h: u32, fmt: DXGI_FORMAT, readable: bool) -> Result<Target> {
    let mut d = D3D11_TEXTURE2D_DESC {
        Width: w.max(1),
        Height: h.max(1),
        MipLevels: 1,
        ArraySize: 1,
        Format: fmt,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | if readable { D3D11_BIND_SHADER_RESOURCE.0 } else { 0 }) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    unsafe {
        let mut tex = None;
        dev.CreateTexture2D(&d, None, Some(&mut tex))?;
        let tex = tex.context("render target")?;
        let mut rtv = None;
        dev.CreateRenderTargetView(&tex, None, Some(&mut rtv))?;
        let srv = if readable {
            let mut v = None;
            dev.CreateShaderResourceView(&tex, None, Some(&mut v))?;
            v
        } else {
            None
        };
        d.Usage = D3D11_USAGE_STAGING;
        d.BindFlags = 0;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut stage = None;
        dev.CreateTexture2D(&d, None, Some(&mut stage))?;
        Ok(Target { tex, rtv: rtv.context("target view")?, srv, stage: stage.context("staging")?, w: d.Width, h: d.Height })
    }
}

/// Copy a render target to its staging texture and its rows into `out` (tightly packed).
fn read_back(ctx: &ID3D11DeviceContext, t: &Target, bpp: u32, out: &mut [u8]) -> Result<()> {
    let row = (t.w * bpp) as usize;
    unsafe {
        ctx.CopyResource(&t.stage, &t.tex);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&t.stage, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        for y in 0..t.h as usize {
            if (y + 1) * row > out.len() {
                break;
            }
            let src = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), row);
            out[y * row..(y + 1) * row].copy_from_slice(src);
        }
        ctx.Unmap(&t.stage, 0);
    }
    Ok(())
}
