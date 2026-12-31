//! (Shared with mCam.)
//! Tiny custom-drawn widget kit in the style of late-2000s glossy Linux themes:
//! brushed panels, glass highlights, blue selection glow. Three palettes
//! (Glossy Dark, Midnight Blue, Glass Light) and full right-to-left mirroring.
//!
//! Shapes are rasterized on the CPU with tiny-skia straight into a GDI DIB section
//! (no GPU use at all); text is drawn on top with GDI. Colours are given as RGB but
//! stored swapped, because the DIB is BGRA while tiny-skia thinks it's RGBA.

use std::sync::atomic::{AtomicUsize, Ordering};
use tiny_skia::*;
#[cfg(windows)]
use windows::Win32::Foundation::{COLORREF, RECT};
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows::core::PCWSTR;

#[cfg(windows)]
pub type SurfaceDc = HDC;
#[cfg(not(windows))]
pub type SurfaceDc = ();

#[cfg(windows)]
pub type FontHandle = HFONT;
#[cfg(not(windows))]
pub type FontHandle = *mut std::ffi::c_void;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn mcut_ct_font_new(family: *const std::ffi::c_char, px: f32, weight: i32, italic: bool) -> *mut std::ffi::c_void;
    fn mcut_ct_font_release(font: *mut std::ffi::c_void);
    fn mcut_ct_measure_width(font: *mut std::ffi::c_void, utf8: *const std::ffi::c_char, len: usize, tracking: f32) -> f32;
    fn mcut_ct_draw_ui_text(
        buf: *mut u8,
        buf_w: u32,
        buf_h: u32,
        font: *mut std::ffi::c_void,
        utf8: *const std::ffi::c_char,
        len: usize,
        rx: i32,
        ry: i32,
        rw: i32,
        rh: i32,
        rgb_color: u32,
        align: i32,
        wrap: bool,
        rtl: bool,
        has_clip: bool,
        cx: i32,
        cy: i32,
        cw: i32,
        ch: i32,
    );
}

/// Colour from RGB(A), pre-swapped for the BGRA surface.
pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(b, g, r, a)
}
pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    rgba(r, g, b, 255)
}
fn c(x: Rgba) -> Color {
    rgba(x[0], x[1], x[2], x[3])
}

// ------------------------------------------------------------------ themes

type Rgba = [u8; 4];

const fn o(r: u8, g: u8, b: u8) -> Rgba {
    [r, g, b, 255]
}
const fn a(r: u8, g: u8, b: u8, al: u8) -> Rgba {
    [r, g, b, al]
}

pub struct Theme {
    pub dark: bool,
    /// Modern flat look: no gloss, thin borders, small corners.
    pub flat: bool,
    pub radius: f32,
    /// Selection fill (top, bottom) and the text colour on it.
    sel: (Rgba, Rgba),
    pub on_sel: u32,
    popup_border: Rgba,
    /// Menu bar / status bar / toolbar strips.
    bar: (Rgba, Rgba),
    bg: (Rgba, Rgba),
    header: [Rgba; 4],
    header_hl: Rgba,
    header_line: Rgba,
    sidebar: (Rgba, Rgba),
    sidebar_edge: Rgba,
    sidebar_hl: Rgba,
    panel: (Rgba, Rgba),
    panel_border: Rgba,
    panel_inner: Rgba,
    strip: (Rgba, Rgba),
    strip_sep: Rgba,
    button: (Rgba, Rgba),
    button_hover: (Rgba, Rgba),
    button_pressed: (Rgba, Rgba),
    button_border: Rgba,
    gloss: (u8, u8),
    field: (Rgba, Rgba),
    field_border: Rgba,
    field_hl: Rgba,
    check_off: (Rgba, Rgba),
    check_hover: (Rgba, Rgba),
    check_border: Rgba,
    groove: (Rgba, Rgba),
    groove_border: Rgba,
    popup: (Rgba, Rgba),
    arrow: Rgba,
    disabled: Rgba,
    pub text: u32,
    pub dim: u32,
    pub head: u32,
    pub accent: u32,
    pub rec: u32,
    pub warn: u32,
    pub shadow: u32,
    /// Native edit boxes (0xRRGGBB).
    pub edit_bg: u32,
    pub edit_text: u32,
}

pub const THEME_KEYS: [&str; 6] = ["th_modern_dark", "th_modern_light", "th_contrast", "th_dark", "th_blue", "th_light"];

static THEMES: [Theme; 6] = [
    // Modern Dark (flat charcoal)
    Theme {
        dark: true,
        flat: true,
        radius: 3.0,
        sel: (o(44, 116, 216), o(44, 116, 216)),
        on_sel: 0xFFFFFF,
        popup_border: o(70, 70, 76),
        bar: (o(40, 40, 44), o(40, 40, 44)),
        bg: (o(24, 24, 26), o(24, 24, 26)),
        header: [o(40, 40, 44), o(40, 40, 44), o(40, 40, 44), o(40, 40, 44)],
        header_hl: a(255, 255, 255, 0),
        header_line: o(16, 16, 18),
        sidebar: (o(30, 30, 33), o(30, 30, 33)),
        sidebar_edge: o(16, 16, 18),
        sidebar_hl: a(255, 255, 255, 0),
        panel: (o(34, 34, 37), o(34, 34, 37)),
        panel_border: o(16, 16, 18),
        panel_inner: a(255, 255, 255, 0),
        strip: (a(255, 255, 255, 9), a(255, 255, 255, 9)),
        strip_sep: a(0, 0, 0, 120),
        button: (o(56, 56, 61), o(52, 52, 57)),
        button_hover: (o(68, 68, 74), o(64, 64, 70)),
        button_pressed: (o(40, 40, 44), o(40, 40, 44)),
        button_border: o(22, 22, 24),
        gloss: (0, 0),
        field: (o(22, 22, 24), o(22, 22, 24)),
        field_border: o(60, 60, 66),
        field_hl: a(255, 255, 255, 0),
        check_off: (o(22, 22, 24), o(22, 22, 24)),
        check_hover: (o(36, 36, 40), o(36, 36, 40)),
        check_border: o(90, 90, 98),
        groove: (o(20, 20, 22), o(20, 20, 22)),
        groove_border: o(60, 60, 66),
        popup: (o(44, 44, 48), o(44, 44, 48)),
        arrow: a(220, 220, 225, 230),
        disabled: a(34, 34, 37, 150),
        text: 0xE4E4E6,
        dim: 0x9A9AA2,
        head: 0xFFFFFF,
        accent: 0x5AA2FF,
        rec: 0xFF5A4E,
        warn: 0xFFC14D,
        shadow: 0x000000,
        edit_bg: 0x161618,
        edit_text: 0xE4E4E6,
    },
    // Modern Light (flat)
    Theme {
        dark: false,
        flat: true,
        radius: 3.0,
        sel: (o(26, 115, 232), o(26, 115, 232)),
        on_sel: 0xFFFFFF,
        popup_border: o(190, 190, 198),
        bar: (o(232, 232, 236), o(232, 232, 236)),
        bg: (o(220, 220, 224), o(220, 220, 224)),
        header: [o(232, 232, 236), o(232, 232, 236), o(232, 232, 236), o(232, 232, 236)],
        header_hl: a(255, 255, 255, 0),
        header_line: o(196, 196, 204),
        sidebar: (o(236, 236, 240), o(236, 236, 240)),
        sidebar_edge: o(196, 196, 204),
        sidebar_hl: a(255, 255, 255, 0),
        panel: (o(248, 248, 250), o(248, 248, 250)),
        panel_border: o(200, 200, 208),
        panel_inner: a(255, 255, 255, 0),
        strip: (a(0, 0, 0, 10), a(0, 0, 0, 10)),
        strip_sep: a(0, 0, 0, 40),
        button: (o(255, 255, 255), o(250, 250, 252)),
        button_hover: (o(236, 242, 252), o(232, 239, 251)),
        button_pressed: (o(214, 220, 232), o(214, 220, 232)),
        button_border: o(196, 196, 204),
        gloss: (0, 0),
        field: (o(255, 255, 255), o(255, 255, 255)),
        field_border: o(186, 186, 196),
        field_hl: a(255, 255, 255, 0),
        check_off: (o(255, 255, 255), o(255, 255, 255)),
        check_hover: (o(236, 242, 252), o(236, 242, 252)),
        check_border: o(140, 140, 150),
        groove: (o(214, 214, 222), o(214, 214, 222)),
        groove_border: o(190, 190, 198),
        popup: (o(255, 255, 255), o(255, 255, 255)),
        arrow: a(60, 60, 68, 230),
        disabled: a(248, 248, 250, 160),
        text: 0x1E1E22,
        dim: 0x66666E,
        head: 0x111114,
        accent: 0x1A6FE0,
        rec: 0xD02A20,
        warn: 0xA86400,
        shadow: 0xFFFFFF,
        edit_bg: 0xFFFFFF,
        edit_text: 0x1E1E22,
    },
    // High Contrast
    Theme {
        dark: true,
        flat: true,
        radius: 0.0,
        sel: (o(26, 235, 255), o(26, 235, 255)),
        on_sel: 0x000000,
        popup_border: o(255, 255, 255),
        bar: (o(0, 0, 0), o(0, 0, 0)),
        bg: (o(0, 0, 0), o(0, 0, 0)),
        header: [o(0, 0, 0), o(0, 0, 0), o(0, 0, 0), o(0, 0, 0)],
        header_hl: a(255, 255, 255, 0),
        header_line: o(255, 255, 255),
        sidebar: (o(0, 0, 0), o(0, 0, 0)),
        sidebar_edge: o(255, 255, 255),
        sidebar_hl: a(255, 255, 255, 0),
        panel: (o(0, 0, 0), o(0, 0, 0)),
        panel_border: o(255, 255, 255),
        panel_inner: a(255, 255, 255, 0),
        strip: (a(255, 255, 255, 0), a(255, 255, 255, 0)),
        strip_sep: o(255, 255, 255),
        button: (o(0, 0, 0), o(0, 0, 0)),
        button_hover: (o(40, 40, 0), o(40, 40, 0)),
        button_pressed: (o(70, 70, 0), o(70, 70, 0)),
        button_border: o(255, 255, 255),
        gloss: (0, 0),
        field: (o(0, 0, 0), o(0, 0, 0)),
        field_border: o(255, 255, 255),
        field_hl: a(255, 255, 255, 0),
        check_off: (o(0, 0, 0), o(0, 0, 0)),
        check_hover: (o(40, 40, 0), o(40, 40, 0)),
        check_border: o(255, 255, 255),
        groove: (o(0, 0, 0), o(0, 0, 0)),
        groove_border: o(255, 255, 255),
        popup: (o(0, 0, 0), o(0, 0, 0)),
        arrow: o(255, 255, 255),
        disabled: a(0, 0, 0, 150),
        text: 0xFFFFFF,
        dim: 0xD8D8D8,
        head: 0xFFFFFF,
        accent: 0xFFFF00,
        rec: 0xFF4040,
        warn: 0xFFFF00,
        shadow: 0x000000,
        edit_bg: 0x000000,
        edit_text: 0xFFFFFF,
    },
    // Glossy Dark
    Theme {
        dark: true,
        flat: false,
        radius: 4.0,
        sel: (o(84, 150, 222), o(34, 86, 160)),
        on_sel: 0xFFFFFF,
        popup_border: o(100, 150, 210),
        bar: (o(58, 64, 74), o(36, 40, 47)),
        bg: (o(44, 48, 55), o(28, 31, 36)),
        header: [o(78, 86, 99), o(52, 58, 68), o(40, 45, 53), o(30, 34, 40)],
        header_hl: a(255, 255, 255, 50),
        header_line: o(12, 14, 17),
        sidebar: (o(26, 29, 34), o(20, 22, 26)),
        sidebar_edge: o(10, 12, 14),
        sidebar_hl: a(255, 255, 255, 18),
        panel: (o(46, 51, 59), o(36, 40, 47)),
        panel_border: o(16, 18, 22),
        panel_inner: a(255, 255, 255, 16),
        strip: (a(255, 255, 255, 26), a(255, 255, 255, 6)),
        strip_sep: a(0, 0, 0, 90),
        button: (o(82, 89, 101), o(46, 51, 59)),
        button_hover: (o(98, 106, 120), o(58, 64, 74)),
        button_pressed: (o(36, 40, 47), o(52, 58, 67)),
        button_border: o(14, 16, 19),
        gloss: (64, 14),
        field: (o(16, 18, 21), o(24, 27, 31)),
        field_border: o(10, 11, 13),
        field_hl: a(255, 255, 255, 22),
        check_off: (o(22, 25, 29), o(48, 53, 61)),
        check_hover: (o(40, 45, 52), o(62, 68, 78)),
        check_border: o(12, 14, 17),
        groove: (o(10, 11, 13), o(30, 33, 38)),
        groove_border: o(8, 9, 11),
        popup: (o(48, 53, 61), o(34, 38, 44)),
        arrow: a(255, 255, 255, 220),
        disabled: a(30, 33, 38, 140),
        text: 0xE8EAED,
        dim: 0x9AA3AD,
        head: 0xFFFFFF,
        accent: 0x8CC4FF,
        rec: 0xFF5A4E,
        warn: 0xFFC86B,
        shadow: 0x000000,
        edit_bg: 0x14171A,
        edit_text: 0xE8EAED,
    },
    // Midnight Blue
    Theme {
        dark: true,
        flat: false,
        radius: 4.0,
        sel: (o(84, 150, 222), o(34, 86, 160)),
        on_sel: 0xFFFFFF,
        popup_border: o(100, 150, 210),
        bar: (o(52, 74, 110), o(26, 40, 66)),
        bg: (o(30, 40, 60), o(14, 20, 34)),
        header: [o(70, 96, 140), o(42, 62, 98), o(30, 46, 76), o(20, 32, 54)],
        header_hl: a(255, 255, 255, 55),
        header_line: o(6, 10, 20),
        sidebar: (o(16, 24, 40), o(10, 16, 28)),
        sidebar_edge: o(4, 8, 16),
        sidebar_hl: a(140, 180, 255, 22),
        panel: (o(36, 50, 76), o(26, 36, 58)),
        panel_border: o(8, 14, 26),
        panel_inner: a(150, 190, 255, 20),
        strip: (a(150, 190, 255, 34), a(150, 190, 255, 6)),
        strip_sep: a(0, 0, 0, 100),
        button: (o(66, 90, 130), o(36, 52, 82)),
        button_hover: (o(84, 112, 160), o(46, 66, 102)),
        button_pressed: (o(26, 38, 60), o(40, 56, 86)),
        button_border: o(6, 12, 24),
        gloss: (70, 14),
        field: (o(10, 16, 28), o(18, 26, 42)),
        field_border: o(4, 8, 16),
        field_hl: a(150, 190, 255, 24),
        check_off: (o(14, 22, 36), o(36, 50, 76)),
        check_hover: (o(30, 44, 70), o(52, 72, 108)),
        check_border: o(6, 12, 24),
        groove: (o(6, 10, 18), o(22, 32, 50)),
        groove_border: o(4, 6, 12),
        popup: (o(40, 56, 86), o(26, 36, 58)),
        arrow: a(220, 235, 255, 230),
        disabled: a(20, 28, 44, 140),
        text: 0xE6EEFF,
        dim: 0x93A6C8,
        head: 0xFFFFFF,
        accent: 0x9FD0FF,
        rec: 0xFF6A5E,
        warn: 0xFFD27A,
        shadow: 0x000814,
        edit_bg: 0x0E1626,
        edit_text: 0xE6EEFF,
    },
    // Glass Light
    Theme {
        dark: false,
        flat: false,
        radius: 4.0,
        sel: (o(84, 150, 222), o(34, 86, 160)),
        on_sel: 0xFFFFFF,
        popup_border: o(100, 150, 210),
        bar: (o(250, 252, 255), o(214, 222, 236)),
        bg: (o(232, 236, 242), o(208, 214, 224)),
        header: [o(252, 253, 255), o(226, 233, 244), o(206, 216, 232), o(190, 202, 222)],
        header_hl: a(255, 255, 255, 255),
        header_line: o(150, 160, 178),
        sidebar: (o(220, 226, 236), o(204, 212, 226)),
        sidebar_edge: o(160, 168, 184),
        sidebar_hl: a(255, 255, 255, 160),
        panel: (o(255, 255, 255), o(236, 240, 246)),
        panel_border: o(160, 168, 182),
        panel_inner: a(255, 255, 255, 200),
        strip: (a(120, 160, 220, 40), a(120, 160, 220, 6)),
        strip_sep: a(150, 160, 180, 120),
        button: (o(255, 255, 255), o(214, 220, 230)),
        button_hover: (o(255, 255, 255), o(196, 220, 248)),
        button_pressed: (o(190, 198, 212), o(220, 226, 236)),
        button_border: o(130, 140, 158),
        gloss: (180, 40),
        field: (o(255, 255, 255), o(246, 248, 251)),
        field_border: o(140, 150, 168),
        field_hl: a(255, 255, 255, 200),
        check_off: (o(255, 255, 255), o(220, 226, 236)),
        check_hover: (o(240, 248, 255), o(200, 224, 250)),
        check_border: o(120, 130, 150),
        groove: (o(170, 178, 192), o(214, 220, 230)),
        groove_border: o(130, 140, 156),
        popup: (o(255, 255, 255), o(236, 240, 246)),
        arrow: a(50, 56, 66, 230),
        disabled: a(236, 240, 246, 150),
        text: 0x1E2228,
        dim: 0x5A6270,
        head: 0x101418,
        accent: 0x1F5FAF,
        rec: 0xD02A20,
        warn: 0xA86400,
        shadow: 0xFFFFFF,
        edit_bg: 0xFFFFFF,
        edit_text: 0x1E2228,
    },
];

static THEME: AtomicUsize = AtomicUsize::new(0);

pub fn set_theme(i: usize) {
    THEME.store(i.min(THEMES.len() - 1), Ordering::Relaxed);
}

pub fn th() -> &'static Theme {
    &THEMES[THEME.load(Ordering::Relaxed)]
}

impl Theme {
    /// Top bar colour as 0xRRGGBB (used to tint the native macOS title bar to match the theme).
    pub fn bar_rgb(&self) -> u32 {
        let b = self.bar.0;
        ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32)
    }
}

/// Text on top of the glossy blue selection (flat themes: `th().on_sel`).
pub const ON_SELECTION: u32 = 0xFFFFFF;

// ------------------------------------------------------------------ primitives

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Normal,
    Bold,
    Small,
    Title,
    Big,
    /// Monospaced digits (timecodes).
    Mono,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

struct TextCmd {
    r: R,
    s: String,
    color: u32,
    font: Font,
    align: Align,
    shadow: bool,
    wrap: bool,
    /// Device-pixel clip rectangle in effect when the text was queued.
    clip: Option<(i32, i32, i32, i32)>,
}

/// Rectangle in logical (96-dpi) units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    /// Mirror horizontally inside a surface `width` wide (right-to-left layout).
    pub fn mirror(&self, width: f32) -> R {
        R::new(width - self.x - self.w, self.y, self.w, self.h)
    }
}

pub fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = 0.4477 * r; // cubic approximation of a quarter circle
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn vgrad(y0: f32, y1: f32, stops: &[(f32, Color)]) -> Shader<'static> {
    LinearGradient::new(
        Point::from_xy(0.0, y0),
        Point::from_xy(0.0, y1),
        stops.iter().map(|(p, c)| GradientStop::new(*p, *c)).collect(),
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(stops[0].1))
}

pub fn radial(cx: f32, cy: f32, r: f32, stops: &[(f32, Color)]) -> Shader<'static> {
    RadialGradient::new(
        Point::from_xy(cx, cy),
        0.0,
        Point::from_xy(cx, cy),
        r,
        stops.iter().map(|(p, c)| GradientStop::new(*p, *c)).collect(),
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(stops[0].1))
}

fn grad2(y: f32, h: f32, pair: (Rgba, Rgba)) -> Shader<'static> {
    vgrad(y, y + h, &[(0.0, c(pair.0)), (1.0, c(pair.1))])
}

pub fn paint(shader: Shader<'static>) -> Paint<'static> {
    Paint { shader, anti_alias: true, ..Default::default() }
}

pub fn solid(c: Color) -> Paint<'static> {
    paint(Shader::SolidColor(c))
}

/// The panel body gradient (also used to repaint behind meters).
pub fn panel_fill(r: R) -> Paint<'static> {
    paint(grad2(r.y, r.h, th().panel))
}

// ------------------------------------------------------------------ canvas

pub struct Canvas<'a> {
    pub pm: PixmapMut<'a>,
    pub scale: f32,
    /// Logical width, for right-to-left mirroring.
    width: f32,
    rtl: bool,
    texts: Vec<TextCmd>,
    /// Shapes and text are clipped to this while it's set (`set_clip`); the mask is
    /// shared (cached) because building a window-sized one is costly.
    clip: Option<(std::rc::Rc<Mask>, (i32, i32, i32, i32))>,
}

impl<'a> Canvas<'a> {
    pub fn new(pm: PixmapMut<'a>, scale: f32, width: f32, rtl: bool) -> Self {
        Self { pm, scale, width, rtl, texts: Vec::new(), clip: None }
    }

    /// Logical -> device transform; in RTL mode geometry is mirrored horizontally.
    fn tf(&self) -> Transform {
        let s = self.scale;
        if self.rtl {
            Transform::from_row(-s, 0.0, 0.0, s, self.width * s, 0.0)
        } else {
            Transform::from_scale(s, s)
        }
    }

    pub fn fill(&mut self, path: &Option<Path>, p: &Paint) {
        if let Some(path) = path {
            let t = self.tf();
            let m = self.clip.as_ref().map(|c| &*c.0);
            self.pm.fill_path(path, p, FillRule::Winding, t, m);
        }
    }

    pub fn stroke(&mut self, path: &Option<Path>, p: &Paint, width: f32) {
        if let Some(path) = path {
            let t = self.tf();
            let st = Stroke { width, ..Default::default() };
            let m = self.clip.as_ref().map(|c| &*c.0);
            self.pm.stroke_path(path, p, &st, t, m);
        }
    }

    /// Clip everything drawn from now on to logical rect `r` (None: no clipping).
    pub fn set_clip(&mut self, r: Option<R>) {
        type Key = (u32, u32, i32, i32, i32, i32);
        thread_local! {
            static MASKS: std::cell::RefCell<Vec<(Key, std::rc::Rc<Mask>)>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let (pw, ph) = (self.pm.width(), self.pm.height());
        self.clip = r.and_then(|r| {
            let (x, y, w, h) = self.dev(r);
            let key = (pw, ph, x, y, w, h);
            let m = MASKS.with(|c| {
                let mut c = c.borrow_mut();
                if let Some((_, m)) = c.iter().find(|(k, _)| *k == key) {
                    return Some(m.clone());
                }
                let mut m = Mask::new(pw, ph)?;
                let rc = Rect::from_xywh(x as f32, y as f32, w.max(1) as f32, h.max(1) as f32)?;
                m.fill_path(&PathBuilder::from_rect(rc), FillRule::Winding, false, Transform::identity());
                let m = std::rc::Rc::new(m);
                if c.len() >= 6 {
                    c.remove(0);
                }
                c.push((key, m.clone()));
                Some(m)
            })?;
            Some((m, (x, y, x + w, y + h)))
        });
    }

    // ---------------------------------------------------------- fast fills
    //
    // Axis-aligned areas are filled row by row straight into the pixels (with partial
    // coverage at the edges, like anti-aliasing), much faster than the general path
    // pipeline. Rounded rectangles get their middle filled this way and only the
    // corner bands drawn as paths.

    /// Device-space bounds of logical x range [x, x + w) (mirrored in RTL).
    fn dev_x(&self, x: f32, w: f32) -> (f32, f32) {
        let s = self.scale;
        if self.rtl {
            let fw = self.width * s;
            (fw - (x + w) * s, fw - x * s)
        } else {
            (x * s, (x + w) * s)
        }
    }

    /// Fill device area [x0, x1) x [y0, y1) with `col(device row)` (straight colour).
    fn fill_area(&mut self, x0: f32, x1: f32, y0: f32, y1: f32, col: &dyn Fn(i32) -> Color) {
        let (pw, ph) = (self.pm.width() as i32, self.pm.height() as i32);
        let (mut cx0, mut cy0, mut cx1, mut cy1) = (0, 0, pw, ph);
        if let Some((_, (a, b, c, d))) = &self.clip {
            (cx0, cy0, cx1, cy1) = (cx0.max(*a), cy0.max(*b), cx1.min(*c), cy1.min(*d));
        }
        let (ix0, ix1) = ((x0.floor() as i32).max(cx0), (x1.ceil() as i32).min(cx1));
        let (iy0, iy1) = ((y0.floor() as i32).max(cy0), (y1.ceil() as i32).min(cy1));
        if ix0 >= ix1 || iy0 >= iy1 {
            return;
        }
        let cov = |i: i32, lo: f32, hi: f32| ((i as f32 + 1.0).min(hi) - (i as f32).max(lo)).clamp(0.0, 1.0);
        let stride = pw as usize * 4;
        let data = self.pm.data_mut();
        for y in iy0..iy1 {
            let cy = cov(y, y0, y1);
            if cy <= 0.0 {
                continue;
            }
            let c = col(y);
            let row = &mut data[y as usize * stride..(y as usize + 1) * stride];
            let put = |px: &mut [u8], k: f32| {
                let mut c2 = c;
                c2.set_alpha(c.alpha() * k);
                let p = c2.premultiply().to_color_u8();
                let (r, g, b, a) = (p.red() as u32, p.green() as u32, p.blue() as u32, p.alpha() as u32);
                if a == 255 {
                    px.copy_from_slice(&[r as u8, g as u8, b as u8, 255]);
                } else if a > 0 {
                    let ia = 255 - a;
                    px[0] = (r + (px[0] as u32 * ia + 127) / 255) as u8;
                    px[1] = (g + (px[1] as u32 * ia + 127) / 255) as u8;
                    px[2] = (b + (px[2] as u32 * ia + 127) / 255) as u8;
                    px[3] = (a + (px[3] as u32 * ia + 127) / 255) as u8;
                }
            };
            // Edge columns with partial coverage; the inside in one go.
            let full0 = (x0.ceil() as i32).max(ix0);
            let full1 = (x1.floor() as i32).min(ix1);
            for x in ix0..ix1 {
                if x >= full0 && x < full1 {
                    continue;
                }
                put(&mut row[x as usize * 4..x as usize * 4 + 4], cov(x, x0, x1) * cy);
            }
            if full1 > full0 {
                let mid = &mut row[full0 as usize * 4..full1 as usize * 4];
                if cy >= 1.0 && c.alpha() >= 1.0 {
                    let p = c.premultiply().to_color_u8();
                    let px = [p.red(), p.green(), p.blue(), p.alpha()];
                    for d in mid.chunks_exact_mut(4) {
                        d.copy_from_slice(&px);
                    }
                } else {
                    for d in mid.chunks_exact_mut(4) {
                        put(d, cy);
                    }
                }
            }
        }
    }

    /// Colour of vertical gradient `stops` (positions 0..1 over logical y0..y1) at y.
    fn grad_at(y: f32, y0: f32, y1: f32, stops: &[(f32, Color)]) -> Color {
        let t = ((y - y0) / (y1 - y0).max(1e-4)).clamp(0.0, 1.0);
        let mut prev = stops[0];
        for &(p, c) in stops {
            if t <= p {
                let k = if p > prev.0 { (t - prev.0) / (p - prev.0) } else { 1.0 };
                let l = |a: f32, b: f32| a + (b - a) * k;
                return Color::from_rgba(l(prev.1.red(), c.red()), l(prev.1.green(), c.green()), l(prev.1.blue(), c.blue()), l(prev.1.alpha(), c.alpha())).unwrap_or(c);
            }
            prev = (p, c);
        }
        prev.1
    }

    /// Rectangle with a vertical gradient (stops over logical y0..y1), fast.
    pub fn vrect(&mut self, r: R, y0: f32, y1: f32, stops: &[(f32, Color)]) {
        if stops.is_empty() {
            return;
        }
        let s = self.scale;
        let (x0, x1) = self.dev_x(r.x, r.w);
        self.fill_area(x0, x1, r.y * s, (r.y + r.h) * s, &|yd| Self::grad_at((yd as f32 + 0.5) / s, y0, y1, stops));
    }

    /// Rounded rectangle filled with a colour or a vertical gradient, fast for big ones.
    pub fn fill_rrect(&mut self, r: R, rad: f32, solid_col: Option<Color>, grad: Option<(f32, f32, &[(f32, Color)])>) {
        let s = self.scale;
        let rad = rad.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        // Rows where the sides are straight: [ys, ye) in device pixels.
        let ys = ((r.y + rad) * s).ceil();
        let ye = ((r.y + r.h - rad) * s).floor();
        let shader = |sc: Option<Color>| -> Paint<'static> {
            match (sc, grad) {
                (Some(c), _) => solid(c),
                (None, Some((y0, y1, st))) => paint(vgrad(y0, y1, st)),
                _ => solid(Color::TRANSPARENT),
            }
        };
        if ye - ys < 4.0 || r.w * s < 8.0 {
            let p = rrect(r.x, r.y, r.w, r.h, rad);
            self.fill(&p, &shader(solid_col));
            return;
        }
        let (x0, x1) = self.dev_x(r.x, r.w);
        match (solid_col, grad) {
            (Some(c), _) => self.fill_area(x0, x1, ys, ye, &|_| c),
            (None, Some((g0, g1, st))) => self.fill_area(x0, x1, ys, ye, &|yd| Self::grad_at((yd as f32 + 0.5) / s, g0, g1, st)),
            _ => {}
        }
        // The two corner bands as paths, ending exactly on the straight part's rows.
        let (x, y, w, h) = (r.x, r.y, r.w, r.h);
        let k = 0.4477 * rad;
        let (lys, lye) = (ys / s, ye / s);
        let mut pb = PathBuilder::new();
        pb.move_to(x, lys);
        pb.line_to(x, y + rad);
        pb.cubic_to(x, y + k, x + k, y, x + rad, y);
        pb.line_to(x + w - rad, y);
        pb.cubic_to(x + w - k, y, x + w, y + k, x + w, y + rad);
        pb.line_to(x + w, lys);
        pb.close();
        pb.move_to(x, lye);
        pb.line_to(x, y + h - rad);
        pb.cubic_to(x, y + h - k, x + k, y + h, x + rad, y + h);
        pb.line_to(x + w - rad, y + h);
        pb.cubic_to(x + w - k, y + h, x + w, y + h - k, x + w, y + h - rad);
        pb.line_to(x + w, lye);
        pb.close();
        self.fill(&pb.finish(), &shader(solid_col));
    }

    pub fn rtl(&self) -> bool {
        self.rtl
    }

    /// Logical rect -> device rect (mirrored in RTL mode).
    pub fn dev(&self, r: R) -> (i32, i32, i32, i32) {
        let r = if self.rtl { r.mirror(self.width) } else { r };
        let s = self.scale;
        ((r.x * s).round() as i32, (r.y * s).round() as i32, (r.w * s).round() as i32, (r.h * s).round() as i32)
    }

    /// Draw `pm` scaled into `tile` and repeated across `area` (clipped to it). Images
    /// are placed mirrored in RTL mode but never flipped.
    pub fn image(&mut self, pm: &Pixmap, area: R, tile: R) {
        let (Some(rc), true) = (Rect::from_xywh(area.x, area.y, area.w, area.h), pm.width() > 0) else { return };
        let (sx, sy) = (tile.w / pm.width() as f32, tile.h / pm.height() as f32);
        // In RTL the canvas transform flips x; pre-flip the pattern so the result is upright.
        let pt = if self.rtl {
            Transform::from_row(-sx, 0.0, 0.0, sy, tile.x + tile.w, tile.y)
        } else {
            Transform::from_row(sx, 0.0, 0.0, sy, tile.x, tile.y)
        };
        let shader = Pattern::new(pm.as_ref(), SpreadMode::Repeat, FilterQuality::Bilinear, 1.0, pt);
        let p = Paint { shader, anti_alias: false, ..Default::default() };
        let t = self.tf();
        let m = self.clip.as_ref().map(|c| &*c.0);
        self.pm.fill_rect(rc, &p, t, m);
    }

    pub fn rect(&mut self, r: R, p: &Paint) {
        // Plain colours: straight into the pixels.
        if let Shader::SolidColor(c) = p.shader {
            if r.w > 0.0 && r.h > 0.0 {
                let s = self.scale;
                let (x0, x1) = self.dev_x(r.x, r.w);
                self.fill_area(x0, x1, r.y * s, (r.y + r.h) * s, &|_| c);
            }
            return;
        }
        if let Some(rc) = Rect::from_xywh(r.x, r.y, r.w, r.h) {
            let t = self.tf();
            let m = self.clip.as_ref().map(|c| &*c.0);
            self.pm.fill_rect(rc, p, t, m);
        }
    }

    /// Draw an icon pixmap (rendered at device resolution) at logical x, y.
    /// Icons are placed mirrored in RTL mode but never flipped.
    pub fn icon(&mut self, pm: &Pixmap, x: f32, y: f32) {
        let x = if self.rtl { self.width - x - pm.width() as f32 / self.scale } else { x };
        let (dx, dy) = ((x * self.scale).round() as i32, (y * self.scale).round() as i32);
        self.pm.draw_pixmap(dx, dy, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }

    pub fn text(&mut self, r: R, s: impl Into<String>, color: u32, font: Font, align: Align, shadow: bool) {
        let (r, align) = if self.rtl {
            let al = match align {
                Align::Left => Align::Right,
                Align::Right => Align::Left,
                Align::Center => Align::Center,
            };
            (r.mirror(self.width), al)
        } else {
            (r, align)
        };
        let s: String = s.into();
        if s.is_empty() {
            return;
        }
        let wrap = s.contains('\n');
        let clip = self.clip.as_ref().map(|c| c.1);
        self.texts.push(TextCmd { r, s, color, font, align, shadow, wrap, clip });
    }

    /// Drop the text queued so far that overlaps `r` (something opaque is drawn over it,
    /// and text is painted last).
    pub fn cover_text(&mut self, r: R) {
        let r = if self.rtl { r.mirror(self.width) } else { r };
        self.texts.retain(|t| t.r.x + t.r.w <= r.x || t.r.x >= r.x + r.w || t.r.y + t.r.h <= r.y || t.r.y >= r.y + r.h);
    }

    /// Text that word-wraps inside `r` (hint boxes).
    pub fn text_wrap(&mut self, r: R, s: impl Into<String>, color: u32, font: Font) {
        let r = if self.rtl { r.mirror(self.width) } else { r };
        let align = if self.rtl { Align::Right } else { Align::Left };
        let clip = self.clip.as_ref().map(|c| c.1);
        let s: String = s.into();
        if s.is_empty() {
            return;
        }
        self.texts.push(TextCmd { r, s, color, font, align, shadow: false, wrap: true, clip });
    }

    // ---------------------------------------------------------- widgets

    pub fn background(&mut self, w: f32, h: f32) {
        let bg = th().bg;
        self.vrect(R::new(0.0, 0.0, w, h), 0.0, h, &[(0.0, c(bg.0)), (1.0, c(bg.1))]);
    }

    /// The window background, only over `r` (`h`: window height, for the gradient).
    pub fn background_in(&mut self, r: R, h: f32) {
        let bg = th().bg;
        self.vrect(r, 0.0, h, &[(0.0, c(bg.0)), (1.0, c(bg.1))]);
    }

    pub fn header(&mut self, r: R) {
        let t = th();
        let hd = t.header;
        self.vrect(r, r.y, r.y + r.h, &[(0.0, c(hd[0])), (0.48, c(hd[1])), (0.52, c(hd[2])), (1.0, c(hd[3]))]);
        self.rect(R::new(r.x, r.y, r.w, 1.0), &solid(c(t.header_hl)));
        self.rect(R::new(r.x, r.y + r.h - 1.0, r.w, 1.0), &solid(c(t.header_line)));
    }

    pub fn sidebar(&mut self, r: R) {
        let t = th();
        self.vrect(r, r.y, r.y + r.h, &[(0.0, c(t.sidebar.0)), (1.0, c(t.sidebar.1))]);
        self.rect(R::new(r.x + r.w - 1.0, r.y, 1.0, r.h), &solid(c(t.sidebar_edge)));
        self.rect(R::new(r.x + r.w, r.y, 1.0, r.h), &solid(c(t.sidebar_hl)));
    }

    /// Selection highlight (nav item, list row, segmented toggle). Glossy themes get the
    /// blue glass; flat themes a plain fill in the theme's selection colour.
    pub fn selection(&mut self, r: R, strong: bool) {
        let t = th();
        if t.flat {
            let mut col = t.sel.0;
            if !strong {
                col[3] = 90;
            }
            self.fill(&rrect(r.x, r.y, r.w, r.h, t.radius), &solid(c(col)));
            return;
        }
        let p = rrect(r.x, r.y, r.w, r.h, 5.0);
        let (top, bot) = if strong { (rgb(84, 150, 222), rgb(34, 86, 160)) } else { (rgb(64, 110, 165), rgb(36, 64, 104)) };
        self.fill(&p, &paint(vgrad(r.y, r.y + r.h, &[(0.0, top), (1.0, bot)])));
        let gloss = rrect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h * 0.48, 4.0);
        self.fill(&gloss, &paint(vgrad(r.y, r.y + r.h * 0.5, &[(0.0, rgba(255, 255, 255, 70)), (1.0, rgba(255, 255, 255, 18))])));
        self.stroke(&p, &solid(rgba(140, 200, 255, if strong { 200 } else { 110 })), 1.0);
    }

    /// Rounded group panel with a title strip (empty title: the caller draws tabs).
    pub fn panel(&mut self, r: R, title: &str, icon: Option<&Pixmap>) {
        let t = th();
        let rad = if t.flat { t.radius } else { 7.0 };
        let p = rrect(r.x, r.y, r.w, r.h, rad);
        self.fill_rrect(r, rad, None, Some((r.y, r.y + r.h, &[(0.0, c(t.panel.0)), (1.0, c(t.panel.1))])));
        let strip = rrect(r.x, r.y, r.w, 26.0, rad);
        self.fill(&strip, &paint(grad2(r.y, 26.0, t.strip)));
        self.rect(R::new(r.x + 1.0, r.y + 26.0, r.w - 2.0, 1.0), &solid(c(t.strip_sep)));
        self.stroke(&p, &solid(c(t.panel_border)), 1.0);
        if !t.flat {
            let inner = rrect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0, 6.0);
            self.stroke(&inner, &solid(c(t.panel_inner)), 1.0);
        }
        let mut tx = r.x + 10.0;
        if let Some(i) = icon {
            self.icon(i, r.x + 7.0, r.y + 3.0);
            tx += 22.0;
        }
        if !title.is_empty() {
            self.text(R::new(tx, r.y + 4.0, r.w - 40.0, 20.0), title, t.head, Font::Bold, Align::Left, !t.flat);
        }
    }

    /// A tab in a panel's title strip.
    pub fn tab(&mut self, r: R, active: bool, hover: bool) {
        let t = th();
        if active {
            self.fill(&rrect(r.x, r.y, r.w, r.h, if t.flat { t.radius } else { 4.0 }), &panel_fill(r));
            self.rect(R::new(r.x + 2.0, r.y + r.h - 2.0, r.w - 4.0, 2.0), &solid(c(t.sel.0)));
        } else if hover {
            self.fill(&rrect(r.x, r.y, r.w, r.h, t.radius), &solid(rgba(255, 255, 255, if t.dark { 14 } else { 120 })));
        }
    }

    /// Menu bar / status bar / toolbar strip.
    pub fn bar(&mut self, r: R, line_top: bool) {
        let t = th();
        self.vrect(r, r.y, r.y + r.h, &[(0.0, c(t.bar.0)), (1.0, c(t.bar.1))]);
        let ly = if line_top { r.y } else { r.y + r.h - 1.0 };
        self.rect(R::new(r.x, ly, r.w, 1.0), &solid(c(t.header_line)));
    }

    /// Glossy (or flat) push button. The caller adds the label.
    pub fn button(&mut self, r: R, hover: bool, pressed: bool, accent: bool, enabled: bool) {
        let t = th();
        let p = rrect(r.x, r.y, r.w, r.h, if t.flat { t.radius } else { 4.0 });
        if t.flat {
            let fill = match (accent, hover && enabled, pressed) {
                (true, _, true) => c(t.sel.1),
                (true, true, _) => {
                    let mut x = t.sel.0;
                    for v in x.iter_mut().take(3) {
                        *v = v.saturating_add(18);
                    }
                    c(x)
                }
                (true, false, _) => c(t.sel.0),
                (false, _, true) => c(t.button_pressed.0),
                (false, true, _) => c(t.button_hover.0),
                (false, false, _) => c(t.button.0),
            };
            self.fill_rrect(r, t.radius, Some(fill), None);
            let border = if hover && enabled && t.on_sel == 0 { rgb(255, 255, 0) } else { c(t.button_border) };
            self.stroke(&p, &solid(border), 1.0);
            if !enabled {
                self.fill(&p, &solid(c(t.disabled)));
            }
            return;
        }
        let fill = match (accent, hover && enabled, pressed) {
            (_, _, true) => grad2(r.y, r.h, t.button_pressed),
            (true, true, _) => vgrad(r.y, r.y + r.h, &[(0.0, rgb(96, 164, 236)), (1.0, rgb(40, 96, 172))]),
            (true, false, _) => vgrad(r.y, r.y + r.h, &[(0.0, rgb(78, 142, 214)), (1.0, rgb(34, 82, 150))]),
            (false, true, _) => grad2(r.y, r.h, t.button_hover),
            (false, false, _) => grad2(r.y, r.h, t.button),
        };
        self.fill(&p, &paint(fill));
        if !pressed {
            let gloss = rrect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h * 0.46, 3.0);
            let (g0, g1) = t.gloss;
            self.fill(&gloss, &paint(vgrad(r.y, r.y + r.h * 0.5, &[(0.0, rgba(255, 255, 255, g0)), (1.0, rgba(255, 255, 255, g1))])));
        }
        self.stroke(&p, &solid(c(t.button_border)), 1.0);
        if !enabled {
            self.fill(&p, &solid(c(t.disabled)));
        }
    }

    /// Drop-down field: button look + arrow.
    pub fn select(&mut self, r: R, hover: bool, open: bool, enabled: bool) {
        let t = th();
        self.button(r, hover, open, false, enabled);
        let (ax, ay) = (r.x + r.w - 14.0, r.y + r.h / 2.0);
        let mut pb = PathBuilder::new();
        pb.move_to(ax - 4.5, ay - 2.0);
        pb.line_to(ax + 4.5, ay - 2.0);
        pb.line_to(ax, ay + 3.0);
        pb.close();
        let tri = pb.finish();
        let mut arrow = t.arrow;
        if !enabled {
            arrow[3] /= 3;
        }
        self.fill(&tri, &solid(c(arrow)));
        if !t.flat {
            self.rect(R::new(r.x + r.w - 26.0, r.y + 4.0, 1.0, r.h - 8.0), &solid(rgba(0, 0, 0, 70)));
            self.rect(R::new(r.x + r.w - 25.0, r.y + 4.0, 1.0, r.h - 8.0), &solid(rgba(255, 255, 255, 40)));
        }
    }

    /// Sunken field (behind native edit boxes and hotkey boxes).
    pub fn field(&mut self, r: R, focused: bool) {
        let t = th();
        let rad = if t.flat { t.radius } else { 4.0 };
        let p = rrect(r.x, r.y, r.w, r.h, rad);
        self.fill_rrect(r, rad, None, Some((r.y, r.y + r.h, &[(0.0, c(t.field.0)), (1.0, c(t.field.1))])));
        let fc = if t.flat { c(t.sel.0) } else { rgb(90, 160, 235) };
        self.stroke(&p, &solid(if focused { fc } else { c(t.field_border) }), if focused { 1.6 } else { 1.0 });
        if !t.flat {
            self.rect(R::new(r.x + 3.0, r.y + r.h, r.w - 6.0, 1.0), &solid(c(t.field_hl)));
        }
    }

    /// Check box; the caller draws the label.
    pub fn checkbox(&mut self, x: f32, y: f32, on: bool, hover: bool, enabled: bool) {
        let t = th();
        let p = rrect(x, y, 16.0, 16.0, if t.flat { t.radius.min(3.0) } else { 3.5 });
        let fill = if on {
            if t.flat { Shader::SolidColor(c(t.sel.0)) } else { vgrad(y, y + 16.0, &[(0.0, rgb(108, 176, 245)), (1.0, rgb(38, 96, 176))]) }
        } else if hover {
            grad2(y, 16.0, t.check_hover)
        } else {
            grad2(y, 16.0, t.check_off)
        };
        self.fill(&p, &paint(fill));
        if !t.flat {
            let gloss = rrect(x + 1.0, y + 1.0, 14.0, 7.0, 3.0);
            self.fill(&gloss, &solid(rgba(255, 255, 255, if on { 60 } else { 30 })));
        }
        let hb = if t.flat { c(t.sel.0) } else { rgb(90, 160, 235) };
        self.stroke(&p, &solid(if hover || (on && t.flat) { hb } else { c(t.check_border) }), 1.0);
        if on {
            let mut pb = PathBuilder::new();
            pb.move_to(x + 3.8, y + 8.3);
            pb.line_to(x + 6.8, y + 11.4);
            pb.line_to(x + 12.4, y + 4.8);
            let ck = pb.finish();
            let mark = if t.on_sel == 0 { rgb(0, 0, 0) } else { rgb(255, 255, 255) };
            if !t.flat {
                self.stroke(&ck, &solid(rgba(0, 0, 0, 80)), 3.2);
            }
            self.stroke(&ck, &solid(mark), 2.0);
        }
        if !enabled {
            self.fill(&p, &solid(c(t.disabled)));
        }
    }

    /// Slider with filled groove and a knob.
    pub fn slider(&mut self, r: R, frac: f32, hover: bool, enabled: bool) {
        let t = th();
        let frac = frac.clamp(0.0, 1.0);
        let gh = if t.flat { 4.0 } else { 6.0 };
        let gy = r.y + r.h / 2.0 - gh / 2.0;
        let groove = rrect(r.x, gy, r.w, gh, gh / 2.0);
        self.fill(&groove, &paint(grad2(gy, gh, t.groove)));
        let fw = (r.w * frac).max(gh);
        let filled = rrect(r.x, gy, fw, gh, gh / 2.0);
        if t.flat {
            self.fill(&filled, &solid(c(t.sel.0)));
        } else {
            self.fill(&filled, &paint(vgrad(gy, gy + gh, &[(0.0, rgb(110, 178, 248)), (1.0, rgb(36, 92, 170))])));
            self.stroke(&groove, &solid(c(t.groove_border)), 1.0);
        }
        let (kx, ky) = (r.x + r.w * frac, r.y + r.h / 2.0);
        if t.flat {
            let kr = if hover { 7.0 } else { 6.0 };
            let knob = PathBuilder::from_circle(kx, ky, kr);
            let kc = if t.on_sel == 0 { rgb(255, 255, 0) } else { rgb(240, 240, 244) };
            self.fill(&knob, &solid(kc));
            self.stroke(&knob, &solid(c(t.button_border)), 1.0);
            if !enabled {
                self.fill(&knob, &solid(c(t.disabled)));
            }
            return;
        }
        let kr = 7.5;
        let knob = PathBuilder::from_circle(kx, ky, kr);
        self.fill(&knob, &paint(radial(kx - 2.0, ky - 3.0, kr * 1.6, &[(0.0, rgb(255, 255, 255)), (0.5, rgb(206, 212, 222)), (1.0, rgb(120, 126, 138))])));
        self.stroke(&knob, &solid(if hover { rgb(90, 160, 235) } else { c(t.button_border) }), 1.0);
        if !enabled {
            self.fill(&knob, &solid(c(t.disabled)));
        }
    }

    /// LED-style level meter (0..1 linear amplitude, shown on a dB scale).
    pub fn meter(&mut self, r: R, level: f32, peak: f32) {
        let p = rrect(r.x, r.y, r.w, r.h, 3.0);
        self.fill(&p, &solid(rgb(12, 13, 16)));
        self.stroke(&p, &solid(rgb(6, 7, 8)), 1.0);
        let to_frac = |v: f32| {
            if v <= 0.0 {
                0.0
            } else {
                ((20.0 * v.log10() + 60.0) / 60.0).clamp(0.0, 1.0) // -60 dB .. 0 dB
            }
        };
        let (lf, pf) = (to_frac(level), to_frac(peak));
        let segs = ((r.w - 4.0) / 5.0).floor() as usize;
        for i in 0..segs {
            let f = (i as f32 + 0.5) / segs as f32;
            let lit = f <= lf;
            let base = if f > 0.9 {
                (255, 70, 60)
            } else if f > 0.75 {
                (255, 200, 60)
            } else {
                (80, 220, 110)
            };
            let al = if lit { 255 } else { 38 };
            let sx = r.x + 2.0 + i as f32 * 5.0;
            self.rect(R::new(sx, r.y + 2.0, 4.0, r.h - 4.0), &solid(rgba(base.0, base.1, base.2, al)));
            if lit {
                self.rect(R::new(sx, r.y + 2.0, 4.0, (r.h - 4.0) / 2.0), &solid(rgba(255, 255, 255, 60)));
            }
        }
        if pf > 0.0 {
            let px = r.x + 2.0 + (r.w - 6.0) * pf;
            self.rect(R::new(px, r.y + 2.0, 2.0, r.h - 4.0), &solid(rgb(255, 255, 255)));
        }
    }

    /// Rounded, opaque version of the popup background (hint boxes).
    pub fn popup_bg_rounded(&mut self, w: f32, h: f32) {
        let t = th();
        let shape = rrect(0.5, 0.5, w - 1.0, h - 1.0, if t.flat { t.radius.max(1.0) } else { 6.0 });
        self.fill(&shape, &paint(grad2(0.0, h, t.popup)));
        self.stroke(&shape, &solid(c(t.popup_border)), 1.0);
    }

    pub fn popup_bg(&mut self, w: f32, h: f32) {
        let t = th();
        self.rect(R::new(0.0, 0.0, w, h), &paint(grad2(0.0, h, t.popup)));
        self.stroke(&rrect(0.5, 0.5, w - 1.0, h - 1.0, 2.0), &solid(c(t.popup_border)), 1.0);
    }

    // ---------------------------------------------------------- present

    /// Draw queued text onto the canvas surface (GDI on Windows, CoreText on macOS).
    #[cfg(windows)]
    pub fn flush_text(&mut self, hdc: SurfaceDc, fonts: &Fonts) {
        let _t = crate::prof::time("ui.flush_text");
        let shadow = th().shadow;
        let s = self.scale;
        let (pw, ph) = (self.pm.width() as i32, self.pm.height() as i32);
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
            // GDI state is only changed when it differs from the previous text's.
            let old_font = SelectObject(hdc, fonts.get(Font::Normal).into());
            let mut cur_font = Font::Normal;
            let mut cur_color: Option<u32> = None;
            let mut cur_clip: Option<Option<(i32, i32, i32, i32)>> = None;
            for t in self.texts.drain(..) {
                let mut rc = RECT {
                    left: (t.r.x * s) as i32,
                    top: (t.r.y * s) as i32,
                    right: ((t.r.x + t.r.w) * s) as i32,
                    bottom: ((t.r.y + t.r.h) * s) as i32,
                };
                // Nothing to draw outside the window or the clip.
                let (cl, ct, cr, cb) = t.clip.unwrap_or((0, 0, pw, ph));
                if rc.right <= cl.max(0) || rc.left >= cr.min(pw) || rc.bottom <= ct.max(0) || rc.top >= cb.min(ph) || rc.right <= rc.left {
                    continue;
                }
                if cur_clip != Some(t.clip) {
                    match t.clip {
                        Some((l, tp, r, b)) => {
                            let rgn = CreateRectRgn(l, tp, r, b);
                            SelectClipRgn(hdc, Some(rgn));
                            let _ = DeleteObject(rgn.into());
                        }
                        None => {
                            SelectClipRgn(hdc, None);
                        }
                    }
                    cur_clip = Some(t.clip);
                }
                if cur_font != t.font {
                    SelectObject(hdc, fonts.get(t.font).into());
                    cur_font = t.font;
                }
                let mut flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
                if t.wrap {
                    flags = DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS;
                }
                if self.rtl {
                    flags |= DT_RTLREADING;
                }
                flags |= match t.align {
                    Align::Left => DT_LEFT,
                    Align::Center => DT_CENTER,
                    Align::Right => DT_RIGHT,
                };
                let mut w: Vec<u16> = t.s.encode_utf16().collect();
                if t.shadow {
                    let mut sh = rc;
                    sh.left += 1;
                    sh.top += 1;
                    sh.right += 1;
                    sh.bottom += 1;
                    SetTextColor(hdc, colorref(shadow));
                    cur_color = Some(shadow);
                    DrawTextW(hdc, &mut w, &mut sh, flags);
                }
                if cur_color != Some(t.color) {
                    SetTextColor(hdc, colorref(t.color));
                    cur_color = Some(t.color);
                }
                DrawTextW(hdc, &mut w, &mut rc, flags);
            }
            SelectClipRgn(hdc, None);
            SelectObject(hdc, old_font);
        }
    }

    /// Draw queued text onto the BGRA pixel buffer using CoreText on macOS.
    #[cfg(target_os = "macos")]
    pub fn flush_text(&mut self, _dc: SurfaceDc, fonts: &Fonts) {
        let _t = crate::prof::time("ui.flush_text");
        let shadow = th().shadow;
        let s = self.scale;
        let (pw, ph) = (self.pm.width(), self.pm.height());
        let (pwi, phi) = (pw as i32, ph as i32);
        let rtl = self.rtl;
        let buf = self.pm.data_mut();
        for t in self.texts.drain(..) {
            let left = (t.r.x * s) as i32;
            let top = (t.r.y * s) as i32;
            let right = ((t.r.x + t.r.w) * s) as i32;
            let bottom = ((t.r.y + t.r.h) * s) as i32;
            let (cl, ct, cr, cb) = t.clip.unwrap_or((0, 0, pwi, phi));
            if right <= cl.max(0) || left >= cr.min(pwi) || bottom <= ct.max(0) || top >= cb.min(phi) || right <= left || bottom <= top {
                continue;
            }
            let (has_clip, cx, cy, cw, ch) = match t.clip {
                Some((l, tp, r, b)) => (true, l, tp, (r - l).max(0), (b - tp).max(0)),
                None => (false, 0, 0, 0, 0),
            };
            let align = match t.align {
                Align::Left => 0,
                Align::Center => 1,
                Align::Right => 2,
            };
            let font = fonts.get(t.font);
            let rw = right - left;
            let rh = bottom - top;
            if t.shadow {
                unsafe {
                    mcut_ct_draw_ui_text(
                        buf.as_mut_ptr(),
                        pw,
                        ph,
                        font,
                        t.s.as_ptr() as *const std::ffi::c_char,
                        t.s.len(),
                        left + 1,
                        top + 1,
                        rw,
                        rh,
                        shadow,
                        align,
                        t.wrap,
                        rtl,
                        has_clip,
                        cx,
                        cy,
                        cw,
                        ch,
                    );
                }
            }
            unsafe {
                mcut_ct_draw_ui_text(
                    buf.as_mut_ptr(),
                    pw,
                    ph,
                    font,
                    t.s.as_ptr() as *const std::ffi::c_char,
                    t.s.len(),
                    left,
                    top,
                    rw,
                    rh,
                    t.color,
                    align,
                    t.wrap,
                    rtl,
                    has_clip,
                    cx,
                    cy,
                    cw,
                    ch,
                );
            }
        }
    }
}

/// 0xRRGGBB -> GDI COLORREF (0x00BBGGRR).
#[cfg(windows)]
pub fn colorref(c: u32) -> COLORREF {
    COLORREF(((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF))
}

pub struct Fonts {
    normal: FontHandle,
    bold: FontHandle,
    small: FontHandle,
    title: FontHandle,
    big: FontHandle,
    mono: FontHandle,
}

impl Fonts {
    #[cfg(windows)]
    pub fn new(scale: f32) -> Self {
        let mk_face = |px: f32, weight: i32, face: PCWSTR| unsafe {
            CreateFontW(
                -(px * scale).round() as i32,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                face,
            )
        };
        let mk = |px: f32, weight: i32| mk_face(px, weight, PCWSTR(windows::core::w!("Segoe UI").as_ptr()));
        Self {
            normal: mk(12.5, 400),
            bold: mk(12.5, 700),
            small: mk(11.0, 400),
            title: mk(20.0, 700),
            big: mk(14.5, 600),
            mono: mk_face(13.0, 600, PCWSTR(windows::core::w!("Consolas").as_ptr())),
        }
    }

    #[cfg(target_os = "macos")]
    pub fn new(scale: f32) -> Self {
        let mk_face = |px: f32, weight: i32, face: &str| unsafe {
            let c = std::ffi::CString::new(face).unwrap();
            mcut_ct_font_new(c.as_ptr(), (px * scale).max(6.0), weight, false)
        };
        let mk = |px: f32, weight: i32| mk_face(px, weight, "Segoe UI");
        Self {
            normal: mk(12.5, 400),
            bold: mk(12.5, 700),
            small: mk(11.0, 400),
            title: mk(20.0, 700),
            big: mk(14.5, 600),
            mono: mk_face(13.0, 600, "Consolas"),
        }
    }

    pub fn get(&self, f: Font) -> FontHandle {
        match f {
            Font::Normal => self.normal,
            Font::Bold => self.bold,
            Font::Small => self.small,
            Font::Title => self.title,
            Font::Big => self.big,
            Font::Mono => self.mono,
        }
    }

    pub fn normal(&self) -> FontHandle {
        self.normal
    }

    /// Width of `s` in device pixels.
    pub fn measure_width(&self, f: Font, s: &str) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        #[cfg(windows)]
        unsafe {
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, self.get(f).into());
            let w: Vec<u16> = s.encode_utf16().collect();
            let mut sz = windows::Win32::Foundation::SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &w, &mut sz);
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
            sz.cx as f32
        }
        #[cfg(target_os = "macos")]
        unsafe {
            mcut_ct_measure_width(self.get(f), s.as_ptr() as *const std::ffi::c_char, s.len(), 0.0)
        }
    }
}

/// A 32-bit top-down BGRA surface tiny-skia can draw into directly.
#[cfg(windows)]
pub struct Surface {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: u32,
    pub h: u32,
}

#[cfg(target_os = "macos")]
pub struct Surface {
    pub dc: SurfaceDc,
    bits: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

#[cfg(windows)]
impl Surface {
    pub fn new(w: u32, h: u32) -> Option<Self> {
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bmp.into());
            Some(Self { dc, bmp, old, bits: bits as *mut u8, w, h })
        }
    }

    pub fn pixmap(&mut self) -> PixmapMut<'_> {
        let len = (self.w * self.h * 4) as usize;
        let data = unsafe { std::slice::from_raw_parts_mut(self.bits, len) };
        PixmapMut::from_bytes(data, self.w, self.h).expect("surface size")
    }

    /// The raw BGRA pixels (top-down rows, `w * 4` bytes each).
    pub fn bytes(&mut self) -> &mut [u8] {
        let len = (self.w * self.h * 4) as usize;
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }
}

#[cfg(target_os = "macos")]
impl Surface {
    pub fn new(w: u32, h: u32) -> Option<Self> {
        if w == 0 || h == 0 {
            return None;
        }
        let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        Some(Self { dc: (), bits: vec![0u8; len], w, h })
    }

    pub fn pixmap(&mut self) -> PixmapMut<'_> {
        PixmapMut::from_bytes(&mut self.bits, self.w, self.h).expect("surface size")
    }

    /// The raw BGRA pixels (top-down rows, `w * 4` bytes each).
    pub fn bytes(&mut self) -> &mut [u8] {
        &mut self.bits
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            for f in [self.normal, self.bold, self.small, self.title, self.big, self.mono] {
                let _ = DeleteObject(f.into());
            }
        }
        #[cfg(target_os = "macos")]
        unsafe {
            for f in [self.normal, self.bold, self.small, self.title, self.big, self.mono] {
                mcut_ct_font_release(f);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
