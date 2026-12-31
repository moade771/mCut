//! (Shared with mCam, plus the mCut icons at the end.)
//! Procedurally drawn icons in a glossy late-2000s desktop style: chrome bevels,
//! glass highlights, saturated gradients. Original artwork, drawn on a 32x32 grid
//! and rendered at any pixel size (so they stay sharp at high DPI).

use tiny_skia::*;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

use crate::ui::{radial, rgb, rgba, rrect, vgrad};

struct Ic {
    pm: Pixmap,
    t: Transform,
}

impl Ic {
    fn new(size: u32) -> Self {
        let s = size as f32 / 32.0;
        Self { pm: Pixmap::new(size, size).unwrap(), t: Transform::from_scale(s, s) }
    }
    fn fill(&mut self, p: &Option<Path>, shader: Shader<'static>) {
        if let Some(p) = p {
            let paint = Paint { shader, anti_alias: true, ..Default::default() };
            self.pm.fill_path(p, &paint, FillRule::Winding, self.t, None);
        }
    }
    fn stroke(&mut self, p: &Option<Path>, c: Color, w: f32) {
        if let Some(p) = p {
            let paint = Paint { shader: Shader::SolidColor(c), anti_alias: true, ..Default::default() };
            let st = Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            self.pm.stroke_path(p, &paint, &st, self.t, None);
        }
    }
    fn solid(c: Color) -> Shader<'static> {
        Shader::SolidColor(c)
    }
    /// Soft drop shadow under the whole icon.
    fn shadow(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) {
        let p = PathBuilder::from_oval(Rect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0).unwrap());
        self.fill(&p, radial(cx, cy, rx, &[(0.0, rgba(0, 0, 0, 110)), (1.0, rgba(0, 0, 0, 0))]));
    }
}

fn path(f: impl FnOnce(&mut PathBuilder)) -> Option<Path> {
    let mut pb = PathBuilder::new();
    f(&mut pb);
    pb.finish()
}

/// Big round record button (red glass sphere). `recording` draws a stop square.
pub fn record(size: u32, recording: bool) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.0, 12.0, 3.0);
    let ring = PathBuilder::from_circle(16.0, 15.5, 15.0);
    ic.fill(&ring, vgrad(0.5, 30.5, &[(0.0, rgb(235, 238, 242)), (0.5, rgb(140, 146, 156)), (1.0, rgb(70, 74, 82))]));
    let ball = PathBuilder::from_circle(16.0, 15.5, 12.3);
    let (a, b, c) = if recording {
        (rgb(255, 140, 120), rgb(220, 30, 20), rgb(110, 0, 0))
    } else {
        (rgb(255, 110, 100), rgb(196, 22, 22), rgb(90, 0, 0))
    };
    ic.fill(&ball, radial(16.0, 21.0, 15.0, &[(0.0, a), (0.55, b), (1.0, c)]));
    ic.stroke(&ball, rgba(60, 0, 0, 200), 0.8);
    if recording {
        let sq = rrect(11.5, 11.0, 9.0, 9.0, 1.6);
        ic.fill(&sq, vgrad(11.0, 20.0, &[(0.0, rgb(255, 255, 255)), (1.0, rgb(220, 220, 225))]));
    }
    let gloss = PathBuilder::from_oval(Rect::from_xywh(7.5, 4.5, 17.0, 10.0).unwrap());
    ic.fill(&gloss, vgrad(4.5, 14.5, &[(0.0, rgba(255, 255, 255, 200)), (1.0, rgba(255, 255, 255, 10))]));
    ic.pm
}

/// Flat-panel monitor with a blue glass screen.
pub fn monitor(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.5, 11.0, 2.5);
    // stand
    let neck = path(|p| {
        p.move_to(13.0, 22.0);
        p.line_to(19.0, 22.0);
        p.line_to(20.5, 27.5);
        p.line_to(11.5, 27.5);
        p.close();
    });
    ic.fill(&neck, vgrad(22.0, 28.0, &[(0.0, rgb(120, 124, 132)), (1.0, rgb(210, 214, 220))]));
    let base = rrect(8.0, 26.5, 16.0, 3.0, 1.5);
    ic.fill(&base, vgrad(26.5, 29.5, &[(0.0, rgb(230, 232, 236)), (1.0, rgb(120, 124, 132))]));
    // bezel
    let bezel = rrect(1.5, 3.0, 29.0, 20.5, 2.5);
    ic.fill(&bezel, vgrad(3.0, 23.5, &[(0.0, rgb(92, 96, 104)), (0.5, rgb(40, 42, 47)), (1.0, rgb(18, 19, 22))]));
    ic.stroke(&bezel, rgb(8, 8, 10), 0.8);
    let bevel = rrect(2.2, 3.7, 27.6, 19.1, 2.0);
    ic.stroke(&bevel, rgba(255, 255, 255, 60), 0.6);
    // screen
    let screen = rrect(4.0, 5.5, 24.0, 15.0, 1.0);
    ic.fill(&screen, vgrad(5.5, 20.5, &[(0.0, rgb(80, 170, 255)), (0.6, rgb(24, 92, 196)), (1.0, rgb(10, 40, 110))]));
    // glare
    let glare = path(|p| {
        p.move_to(4.0, 5.5);
        p.line_to(28.0, 5.5);
        p.line_to(28.0, 9.0);
        p.quad_to(16.0, 11.5, 4.0, 15.0);
        p.close();
    });
    ic.fill(&glare, vgrad(5.5, 15.0, &[(0.0, rgba(255, 255, 255, 120)), (1.0, rgba(255, 255, 255, 15))]));
    ic.pm
}

/// Chrome loudspeaker with blue sound waves.
pub fn speaker(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(14.0, 28.0, 10.0, 2.5);
    let body = path(|p| {
        p.move_to(3.0, 11.5);
        p.line_to(9.0, 11.5);
        p.line_to(17.0, 4.5);
        p.line_to(17.0, 27.5);
        p.line_to(9.0, 20.5);
        p.line_to(3.0, 20.5);
        p.close();
    });
    ic.fill(&body, vgrad(4.5, 27.5, &[(0.0, rgb(250, 251, 253)), (0.45, rgb(176, 182, 192)), (0.55, rgb(120, 126, 136)), (1.0, rgb(196, 200, 208))]));
    ic.stroke(&body, rgb(40, 42, 48), 1.0);
    let hl = path(|p| {
        p.move_to(4.0, 12.5);
        p.line_to(9.5, 12.5);
        p.line_to(16.0, 6.8);
        p.line_to(16.0, 15.0);
        p.line_to(4.0, 15.0);
        p.close();
    });
    ic.fill(&hl, Ic::solid(rgba(255, 255, 255, 70)));
    for (r, a) in [(6.0f32, 255u8), (10.5, 200)] {
        let arc = path(|p| {
            let (cx, cy) = (17.5, 16.0);
            p.move_to(cx + r * 0.62, cy - r * 0.78);
            p.quad_to(cx + r * 1.25, cy, cx + r * 0.62, cy + r * 0.78);
        });
        ic.stroke(&arc, rgba(10, 40, 90, a), 3.6);
        ic.stroke(&arc, rgba(90, 180, 255, a), 2.2);
    }
    ic.pm
}

/// Studio microphone: chrome grille capsule on a stand.
pub fn mic(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.5, 9.0, 2.2);
    // stand
    let yoke = path(|p| {
        p.move_to(8.5, 14.0);
        p.quad_to(8.5, 22.5, 16.0, 22.5);
        p.quad_to(23.5, 22.5, 23.5, 14.0);
    });
    ic.stroke(&yoke, rgb(30, 32, 36), 3.2);
    ic.stroke(&yoke, rgb(170, 176, 186), 1.6);
    let stem = rrect(15.0, 22.0, 2.0, 5.5, 0.8);
    ic.fill(&stem, vgrad(22.0, 27.5, &[(0.0, rgb(200, 204, 210)), (1.0, rgb(100, 104, 112))]));
    let base = rrect(10.0, 27.0, 12.0, 2.6, 1.3);
    ic.fill(&base, vgrad(27.0, 29.6, &[(0.0, rgb(90, 94, 102)), (1.0, rgb(30, 32, 36))]));
    // capsule
    let cap = rrect(10.5, 2.0, 11.0, 18.0, 5.5);
    ic.fill(&cap, vgrad(2.0, 20.0, &[(0.0, rgb(245, 247, 250)), (0.5, rgb(150, 156, 166)), (1.0, rgb(80, 84, 92))]));
    ic.stroke(&cap, rgb(36, 38, 44), 0.9);
    for i in 0..5 {
        let y = 5.0 + i as f32 * 2.4;
        let line = path(|p| {
            p.move_to(12.0, y);
            p.line_to(20.0, y);
        });
        ic.stroke(&line, rgba(40, 44, 52, 150), 0.8);
    }
    let band = rrect(10.3, 15.5, 11.4, 2.6, 1.0);
    ic.fill(&band, vgrad(15.5, 18.1, &[(0.0, rgb(70, 74, 82)), (1.0, rgb(20, 22, 26))]));
    let gloss = rrect(12.2, 3.0, 3.2, 11.0, 1.6);
    ic.fill(&gloss, vgrad(3.0, 14.0, &[(0.0, rgba(255, 255, 255, 200)), (1.0, rgba(255, 255, 255, 20))]));
    ic.pm
}

/// Classic glossy manila folder.
pub fn folder(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 28.5, 13.0, 2.5);
    let back = path(|p| {
        p.move_to(2.0, 7.0);
        p.quad_to(2.0, 5.0, 4.0, 5.0);
        p.line_to(11.0, 5.0);
        p.line_to(13.5, 7.5);
        p.line_to(28.0, 7.5);
        p.quad_to(30.0, 7.5, 30.0, 9.5);
        p.line_to(30.0, 25.0);
        p.line_to(2.0, 25.0);
        p.close();
    });
    ic.fill(&back, vgrad(5.0, 25.0, &[(0.0, rgb(214, 140, 28)), (1.0, rgb(150, 86, 8))]));
    ic.stroke(&back, rgb(100, 56, 4), 0.8);
    // paper sheet peeking out
    let paper = rrect(5.0, 9.0, 22.0, 10.0, 0.8);
    ic.fill(&paper, vgrad(9.0, 19.0, &[(0.0, rgb(255, 255, 255)), (1.0, rgb(220, 222, 226))]));
    let front = path(|p| {
        p.move_to(1.5, 12.5);
        p.quad_to(1.5, 11.0, 3.0, 11.0);
        p.line_to(29.0, 11.0);
        p.quad_to(30.5, 11.0, 30.5, 12.5);
        p.line_to(29.5, 25.5);
        p.quad_to(29.4, 27.0, 28.0, 27.0);
        p.line_to(4.0, 27.0);
        p.quad_to(2.6, 27.0, 2.5, 25.5);
        p.close();
    });
    ic.fill(&front, vgrad(11.0, 27.0, &[(0.0, rgb(255, 222, 110)), (0.5, rgb(250, 186, 50)), (1.0, rgb(222, 140, 20))]));
    ic.stroke(&front, rgb(120, 70, 6), 0.8);
    let gloss = rrect(3.0, 12.0, 26.0, 5.5, 1.5);
    ic.fill(&gloss, vgrad(12.0, 17.5, &[(0.0, rgba(255, 255, 255, 150)), (1.0, rgba(255, 255, 255, 10))]));
    ic.pm
}

/// Graphics chip: green PCB, gold pins, glossy black die.
pub fn chip(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.0, 12.0, 2.2);
    for i in 0..6 {
        let o = 6.0 + i as f32 * 4.0;
        for r in [Rect::from_xywh(o, 1.0, 2.2, 5.0), Rect::from_xywh(o, 26.0, 2.2, 5.0), Rect::from_xywh(1.0, o, 5.0, 2.2), Rect::from_xywh(26.0, o, 5.0, 2.2)]
            .into_iter()
            .flatten()
        {
            let p = Some(PathBuilder::from_rect(r));
            ic.fill(&p, vgrad(r.y(), r.bottom(), &[(0.0, rgb(255, 228, 130)), (1.0, rgb(180, 128, 20))]));
        }
    }
    let pcb = rrect(4.0, 4.0, 24.0, 24.0, 2.5);
    ic.fill(&pcb, vgrad(4.0, 28.0, &[(0.0, rgb(70, 170, 80)), (1.0, rgb(20, 90, 36))]));
    ic.stroke(&pcb, rgb(10, 50, 18), 0.8);
    let die = rrect(9.0, 9.0, 14.0, 14.0, 1.5);
    ic.fill(&die, vgrad(9.0, 23.0, &[(0.0, rgb(70, 74, 82)), (1.0, rgb(12, 13, 15))]));
    ic.stroke(&die, rgb(0, 0, 0), 0.6);
    let gloss = path(|p| {
        p.move_to(9.5, 9.5);
        p.line_to(22.5, 9.5);
        p.line_to(9.5, 20.0);
        p.close();
    });
    ic.fill(&gloss, Ic::solid(rgba(255, 255, 255, 50)));
    ic.pm
}

/// Headphones (preview / listen).
pub fn headphones(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    let band = path(|p| {
        p.move_to(5.0, 19.0);
        p.cubic_to(5.0, 3.0, 27.0, 3.0, 27.0, 19.0);
    });
    ic.stroke(&band, rgb(20, 22, 26), 4.0);
    ic.stroke(&band, rgb(180, 186, 196), 2.0);
    for x in [3.0f32, 21.0] {
        let cup = rrect(x, 16.0, 8.0, 13.0, 3.5);
        ic.fill(&cup, vgrad(16.0, 29.0, &[(0.0, rgb(110, 180, 250)), (1.0, rgb(24, 70, 150))]));
        ic.stroke(&cup, rgb(10, 30, 70), 0.9);
        let gl = rrect(x + 1.2, 17.0, 3.0, 7.0, 1.4);
        ic.fill(&gl, Ic::solid(rgba(255, 255, 255, 110)));
    }
    ic.pm
}

/// Circular refresh arrow.
pub fn refresh(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    let arc = path(|p| {
        p.move_to(25.0, 11.0);
        p.cubic_to(21.0, 3.0, 8.0, 3.5, 6.0, 13.5);
        p.cubic_to(4.5, 22.0, 12.0, 28.0, 19.0, 26.0);
    });
    ic.stroke(&arc, rgb(16, 18, 22), 5.2);
    ic.stroke(&arc, rgb(150, 210, 255), 3.0);
    let head = path(|p| {
        p.move_to(27.5, 3.5);
        p.line_to(27.5, 14.5);
        p.line_to(17.0, 12.0);
        p.close();
    });
    ic.fill(&head, Ic::solid(rgb(150, 210, 255)));
    ic.stroke(&head, rgb(16, 18, 22), 1.0);
    ic.pm
}

/// Chrome gear (settings).
pub fn gear(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.0, 11.0, 2.5);
    let (cx, cy) = (16.0f32, 15.0f32);
    let teeth = 8;
    let gear = path(|p| {
        for i in 0..teeth * 2 {
            let base = i as f32 * std::f32::consts::PI / teeth as f32;
            let (r0, r1) = if i % 2 == 0 { (13.5, 13.5) } else { (10.0, 10.0) };
            let half = std::f32::consts::PI / teeth as f32 * 0.42;
            let (a0, a1) = (base - half, base + half);
            let (x0, y0) = (cx + r0 * a0.cos(), cy + r0 * a0.sin());
            let (x1, y1) = (cx + r1 * a1.cos(), cy + r1 * a1.sin());
            if i == 0 {
                p.move_to(x0, y0);
            } else {
                p.line_to(x0, y0);
            }
            p.line_to(x1, y1);
        }
        p.close();
    });
    ic.fill(&gear, vgrad(1.5, 28.5, &[(0.0, rgb(240, 243, 247)), (0.5, rgb(150, 156, 168)), (1.0, rgb(84, 88, 98))]));
    ic.stroke(&gear, rgb(36, 38, 44), 0.9);
    let hub = PathBuilder::from_circle(cx, cy, 6.0);
    ic.fill(&hub, radial(cx, cy - 2.0, 7.0, &[(0.0, rgb(110, 180, 250)), (1.0, rgb(24, 70, 150))]));
    ic.stroke(&hub, rgb(16, 30, 60), 0.9);
    let hole = PathBuilder::from_circle(cx, cy, 2.4);
    ic.fill(&hole, Ic::solid(rgb(20, 22, 26)));
    let gloss = PathBuilder::from_oval(Rect::from_xywh(cx - 4.5, cy - 5.5, 9.0, 4.5).unwrap());
    ic.fill(&gloss, Ic::solid(rgba(255, 255, 255, 110)));
    ic.pm
}

/// Glossy keyboard (hotkeys).
pub fn keyboard(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 27.0, 14.0, 2.0);
    let body = rrect(1.5, 8.0, 29.0, 17.0, 2.5);
    ic.fill(&body, vgrad(8.0, 25.0, &[(0.0, rgb(96, 100, 110)), (1.0, rgb(30, 32, 36))]));
    ic.stroke(&body, rgb(10, 10, 12), 0.8);
    for row in 0..3 {
        let y = 10.5 + row as f32 * 4.3;
        let n = if row == 2 { 3 } else { 7 };
        for k in 0..n {
            let (x, w) = if row == 2 {
                match k {
                    0 => (4.0, 4.0),
                    1 => (9.0, 14.0),
                    _ => (24.0, 4.0),
                }
            } else {
                (4.0 + k as f32 * 3.55, 3.0)
            };
            let key = rrect(x, y, w, 3.3, 0.7);
            ic.fill(&key, vgrad(y, y + 3.3, &[(0.0, rgb(250, 251, 253)), (1.0, rgb(176, 182, 192))]));
        }
    }
    ic.pm
}

/// Glossy game controller (Game mode).
pub fn gamepad(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 28.0, 13.0, 2.2);
    let parts = [rrect(3.0, 8.0, 26.0, 13.0, 6.5), PathBuilder::from_circle(9.0, 19.5, 6.5), PathBuilder::from_circle(23.0, 19.5, 6.5)];
    for p in &parts {
        ic.stroke(p, rgb(10, 11, 13), 1.8);
    }
    for p in &parts {
        ic.fill(p, vgrad(8.0, 26.0, &[(0.0, rgb(110, 116, 128)), (0.5, rgb(52, 56, 64)), (1.0, rgb(24, 26, 30))]));
    }
    let gloss = rrect(6.0, 9.0, 20.0, 5.0, 2.5);
    ic.fill(&gloss, vgrad(9.0, 14.0, &[(0.0, rgba(255, 255, 255, 120)), (1.0, rgba(255, 255, 255, 10))]));
    // d-pad
    for r in [Rect::from_xywh(6.0, 14.0, 6.0, 2.4), Rect::from_xywh(7.8, 12.2, 2.4, 6.0)].into_iter().flatten() {
        ic.fill(&Some(PathBuilder::from_rect(r)), vgrad(12.0, 18.0, &[(0.0, rgb(230, 232, 236)), (1.0, rgb(150, 154, 162))]));
    }
    // face buttons
    for (cx, cy, c) in [(23.0f32, 12.8f32, rgb(80, 210, 110)), (26.0, 15.2, rgb(240, 70, 60)), (20.0, 15.2, rgb(70, 150, 245)), (23.0, 17.6, rgb(250, 200, 60))] {
        let b = PathBuilder::from_circle(cx, cy, 1.5);
        ic.fill(&b, Ic::solid(c));
        let hl = PathBuilder::from_circle(cx - 0.4, cy - 0.5, 0.6);
        ic.fill(&hl, Ic::solid(rgba(255, 255, 255, 170)));
    }
    ic.pm
}

/// Convert an icon pixmap to a Windows HICON (window / tray icon).
#[cfg(windows)]
pub fn to_hicon(pm: &Pixmap) -> HICON {
    unsafe {
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return HICON::default();
        };
        // Pixmap data is already BGRA (colours were swapped when drawing).
        std::ptr::copy_nonoverlapping(pm.data().as_ptr(), bits as *mut u8, pm.data().len());
        let mask_bits = vec![0u8; ((w + 15) / 16 * 2 * h) as usize];
        let mask = CreateBitmap(w, h, 1, 1, Some(mask_bits.as_ptr() as _));
        let ii = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

// ------------------------------------------------------------------ mCut icons

/// Big round play button (blue glass sphere). `playing` draws pause bars.
pub fn play_ball(size: u32, playing: bool) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.0, 12.0, 3.0);
    let ring = PathBuilder::from_circle(16.0, 15.5, 15.0);
    ic.fill(&ring, vgrad(0.5, 30.5, &[(0.0, rgb(235, 238, 242)), (0.5, rgb(140, 146, 156)), (1.0, rgb(70, 74, 82))]));
    let ball = PathBuilder::from_circle(16.0, 15.5, 12.3);
    ic.fill(&ball, radial(16.0, 21.0, 15.0, &[(0.0, rgb(130, 200, 255)), (0.55, rgb(36, 110, 214)), (1.0, rgb(8, 36, 100))]));
    ic.stroke(&ball, rgba(0, 20, 60, 200), 0.8);
    let white = || vgrad(9.0, 22.0, &[(0.0, rgb(255, 255, 255)), (1.0, rgb(214, 224, 238))]);
    if playing {
        for x in [11.5f32, 17.5] {
            ic.fill(&rrect(x, 10.0, 3.6, 11.5, 1.0), white());
        }
    } else {
        let tri = path(|p| {
            p.move_to(12.5, 9.5);
            p.line_to(22.5, 15.5);
            p.line_to(12.5, 21.5);
            p.close();
        });
        ic.fill(&tri, white());
    }
    let gloss = PathBuilder::from_oval(Rect::from_xywh(7.5, 4.5, 17.0, 10.0).unwrap());
    ic.fill(&gloss, vgrad(4.5, 14.5, &[(0.0, rgba(255, 255, 255, 190)), (1.0, rgba(255, 255, 255, 10))]));
    ic.pm
}

/// Strip of film with sprocket holes (media bin).
pub fn film(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 28.5, 13.0, 2.4);
    let body = rrect(2.0, 5.0, 28.0, 21.0, 2.5);
    ic.fill(&body, vgrad(5.0, 26.0, &[(0.0, rgb(80, 84, 94)), (1.0, rgb(18, 19, 22))]));
    ic.stroke(&body, rgb(6, 6, 8), 0.8);
    for i in 0..6 {
        let x = 4.0 + i as f32 * 4.3;
        for y in [6.5f32, 22.5] {
            ic.fill(&rrect(x, y, 2.4, 2.2, 0.5), Ic::solid(rgb(210, 214, 220)));
        }
    }
    let frame = rrect(5.5, 10.0, 21.0, 11.0, 1.0);
    ic.fill(&frame, vgrad(10.0, 21.0, &[(0.0, rgb(255, 196, 90)), (0.55, rgb(230, 110, 40)), (1.0, rgb(120, 40, 20))]));
    let sun = PathBuilder::from_circle(21.0, 13.5, 2.0);
    ic.fill(&sun, Ic::solid(rgba(255, 250, 210, 230)));
    let hill = path(|p| {
        p.move_to(5.5, 21.0);
        p.quad_to(12.0, 13.0, 19.0, 21.0);
        p.close();
    });
    ic.fill(&hill, Ic::solid(rgba(40, 20, 30, 170)));
    let gloss = rrect(5.5, 10.0, 21.0, 4.5, 1.0);
    ic.fill(&gloss, Ic::solid(rgba(255, 255, 255, 60)));
    ic.pm
}

/// Three chrome sliders (clip adjustments).
pub fn sliders(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.0, 12.0, 2.2);
    for (i, k) in [9.0f32, 21.0, 14.0].into_iter().enumerate() {
        let y = 7.0 + i as f32 * 8.5;
        let line = path(|p| {
            p.move_to(4.0, y);
            p.line_to(28.0, y);
        });
        ic.stroke(&line, rgb(14, 16, 20), 3.6);
        ic.stroke(&line, rgb(110, 180, 250), 1.8);
        let knob = rrect(k - 3.0, y - 4.5, 6.0, 9.0, 2.0);
        ic.fill(&knob, vgrad(y - 4.5, y + 4.5, &[(0.0, rgb(250, 251, 253)), (0.5, rgb(176, 182, 192)), (1.0, rgb(110, 116, 126))]));
        ic.stroke(&knob, rgb(30, 32, 38), 0.8);
    }
    ic.pm
}

/// Glossy capital T (text).
pub fn text_t(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.0, 10.0, 2.2);
    let t = path(|p| {
        p.move_to(4.0, 3.5);
        p.line_to(28.0, 3.5);
        p.line_to(28.0, 10.0);
        p.line_to(19.5, 10.0);
        p.line_to(19.5, 27.5);
        p.line_to(12.5, 27.5);
        p.line_to(12.5, 10.0);
        p.line_to(4.0, 10.0);
        p.close();
    });
    ic.fill(&t, vgrad(3.5, 27.5, &[(0.0, rgb(214, 160, 255)), (0.5, rgb(140, 70, 220)), (1.0, rgb(70, 20, 130))]));
    ic.stroke(&t, rgb(30, 6, 60), 1.0);
    let gloss = rrect(5.0, 4.5, 22.0, 3.0, 1.0);
    ic.fill(&gloss, Ic::solid(rgba(255, 255, 255, 120)));
    ic.pm
}

/// Tray with an arrow pointing out (export).
pub fn export(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    ic.shadow(16.0, 29.0, 12.0, 2.5);
    let tray = path(|p| {
        p.move_to(3.0, 16.0);
        p.line_to(7.0, 16.0);
        p.line_to(7.0, 23.0);
        p.line_to(25.0, 23.0);
        p.line_to(25.0, 16.0);
        p.line_to(29.0, 16.0);
        p.line_to(29.0, 27.0);
        p.line_to(3.0, 27.0);
        p.close();
    });
    ic.fill(&tray, vgrad(16.0, 27.0, &[(0.0, rgb(240, 243, 247)), (0.5, rgb(150, 156, 168)), (1.0, rgb(84, 88, 98))]));
    ic.stroke(&tray, rgb(30, 32, 38), 0.9);
    let arrow = path(|p| {
        p.move_to(16.0, 2.5);
        p.line_to(24.5, 11.0);
        p.line_to(19.5, 11.0);
        p.line_to(19.5, 20.0);
        p.line_to(12.5, 20.0);
        p.line_to(12.5, 11.0);
        p.line_to(7.5, 11.0);
        p.close();
    });
    ic.fill(&arrow, vgrad(2.5, 20.0, &[(0.0, rgb(140, 240, 140)), (0.5, rgb(40, 170, 70)), (1.0, rgb(10, 90, 30))]));
    ic.stroke(&arrow, rgb(6, 50, 16), 0.9);
    let gl = path(|p| {
        p.move_to(16.0, 4.0);
        p.line_to(22.0, 10.0);
        p.line_to(10.0, 10.0);
        p.close();
    });
    ic.fill(&gl, Ic::solid(rgba(255, 255, 255, 90)));
    ic.pm
}

/// Chrome scissors (razor tool).
pub fn scissors(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    for (a, b) in [((7.0f32, 4.0f32), (22.0f32, 21.0f32)), ((25.0, 4.0), (10.0, 21.0))] {
        let blade = path(|p| {
            p.move_to(a.0, a.1);
            p.line_to(b.0, b.1);
        });
        ic.stroke(&blade, rgb(20, 22, 26), 4.2);
        ic.stroke(&blade, rgb(226, 230, 236), 2.4);
    }
    for cx in [9.0f32, 23.0] {
        let ring = PathBuilder::from_circle(cx, 24.5, 4.2);
        ic.stroke(&ring, rgb(10, 20, 50), 3.6);
        ic.stroke(&ring, rgb(90, 170, 250), 2.0);
    }
    let pivot = PathBuilder::from_circle(16.0, 13.0, 1.6);
    ic.fill(&pivot, Ic::solid(rgb(40, 44, 52)));
    ic.pm
}

/// Mouse arrow (selection tool).
pub fn arrow(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    let a = path(|p| {
        p.move_to(9.0, 3.0);
        p.line_to(25.0, 18.5);
        p.line_to(17.5, 19.0);
        p.line_to(21.5, 27.0);
        p.line_to(18.0, 28.5);
        p.line_to(14.0, 20.5);
        p.line_to(9.0, 25.5);
        p.close();
    });
    ic.fill(&a, vgrad(3.0, 28.5, &[(0.0, rgb(255, 255, 255)), (1.0, rgb(200, 206, 216))]));
    ic.stroke(&a, rgb(16, 18, 22), 1.2);
    ic.pm
}

/// Horseshoe magnet (magnetic main track).
pub fn magnet(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    let u = path(|p| {
        p.move_to(8.0, 5.0);
        p.line_to(8.0, 16.0);
        p.cubic_to(8.0, 27.0, 24.0, 27.0, 24.0, 16.0);
        p.line_to(24.0, 5.0);
    });
    ic.stroke(&u, rgb(40, 6, 6), 8.4);
    ic.stroke(&u, rgb(220, 40, 36), 6.0);
    for x in [8.0f32, 24.0] {
        let tip = path(|p| {
            p.move_to(x, 3.5);
            p.line_to(x, 8.5);
        });
        ic.stroke(&tip, rgb(30, 32, 36), 8.4);
        ic.stroke(&tip, rgb(220, 224, 230), 6.0);
    }
    let gl = path(|p| {
        p.move_to(6.5, 10.0);
        p.line_to(6.5, 16.0);
    });
    ic.stroke(&gl, rgba(255, 255, 255, 120), 1.4);
    ic.pm
}

/// Two blocks snapping to a guide line (snapping).
pub fn snap(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    for (x, w) in [(3.0f32, 11.0f32), (18.0, 11.0)] {
        let b = rrect(x, 9.0, w, 14.0, 2.0);
        ic.fill(&b, vgrad(9.0, 23.0, &[(0.0, rgb(130, 200, 255)), (1.0, rgb(30, 90, 180))]));
        ic.stroke(&b, rgb(8, 30, 70), 0.9);
        ic.fill(&rrect(x + 1.0, 10.0, w - 2.0, 5.0, 1.5), Ic::solid(rgba(255, 255, 255, 90)));
    }
    let line = path(|p| {
        p.move_to(16.0, 3.0);
        p.line_to(16.0, 29.0);
    });
    ic.stroke(&line, rgb(60, 40, 0), 3.0);
    ic.stroke(&line, rgb(255, 210, 70), 1.6);
    ic.pm
}

/// Eighth note (audio track).
pub fn note(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    let stem = path(|p| {
        p.move_to(20.0, 22.0);
        p.line_to(20.0, 4.0);
        p.quad_to(27.0, 8.0, 27.0, 14.0);
    });
    ic.stroke(&stem, rgb(6, 40, 16), 3.6);
    ic.stroke(&stem, rgb(90, 220, 120), 2.0);
    let head = PathBuilder::from_oval(Rect::from_xywh(9.5, 18.5, 11.5, 8.5).unwrap());
    ic.fill(&head, radial(13.0, 20.0, 9.0, &[(0.0, rgb(160, 255, 170)), (1.0, rgb(20, 120, 50))]));
    ic.stroke(&head, rgb(6, 40, 16), 0.9);
    ic.pm
}

/// Open hand (hand tool: drag to scroll the timeline).
pub fn hand(size: u32) -> Pixmap {
    let mut ic = Ic::new(size);
    let palm = rrect(8.0, 13.0, 17.0, 15.0, 6.0);
    let fill = || vgrad(4.0, 28.0, &[(0.0, rgb(255, 236, 214)), (1.0, rgb(214, 170, 130))]);
    for (x, top) in [(8.0f32, 7.0f32), (12.3, 4.0), (16.6, 4.5), (20.9, 7.5)] {
        let f = rrect(x, top, 4.0, 14.0, 2.0);
        ic.fill(&f, fill());
        ic.stroke(&f, rgb(90, 56, 30), 0.9);
    }
    let thumb = path(|p| {
        p.move_to(8.5, 21.0);
        p.line_to(3.5, 15.5);
        p.quad_to(2.5, 13.0, 5.0, 13.5);
        p.line_to(10.0, 17.0);
    });
    ic.stroke(&thumb, rgb(90, 56, 30), 4.6);
    ic.stroke(&thumb, rgb(240, 210, 180), 2.8);
    ic.fill(&palm, fill());
    ic.stroke(&palm, rgb(90, 56, 30), 0.9);
    ic.pm
}

// ------------------------------------------------------------------ modern icons

/// Flat line icons for the Modern themes: even 2.4-unit strokes in the text colour with
/// one accent detail, no bevels, gloss or shadows. Same names and sizes as the glossy set.
pub mod modern {
    use super::{Ic, path};
    use crate::ui::rrect;
    use tiny_skia::*;

    /// Line colour and accent for the current theme.
    fn colors() -> (Color, Color) {
        let th = crate::ui::th();
        // `rgb` puts the channels in the canvas's BGRA order.
        let fg = if th.dark { crate::ui::rgb(222, 225, 232) } else { crate::ui::rgb(48, 52, 60) };
        let a = th.accent;
        (fg, crate::ui::rgb((a >> 16) as u8, (a >> 8) as u8, a as u8))
    }

    fn with_alpha(c: Color, a: f32) -> Color {
        let mut c = c;
        c.set_alpha(a);
        c
    }

    const W: f32 = 2.4;

    fn line(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Path> {
        path(|p| {
            p.move_to(x0, y0);
            p.line_to(x1, y1);
        })
    }

    pub fn play(size: u32) -> Pixmap {
        let (_, ac) = colors();
        let mut ic = Ic::new(size);
        ic.fill(&PathBuilder::from_circle(16.0, 16.0, 14.0), Ic::solid(ac));
        let tri = path(|p| {
            p.move_to(13.0, 10.0);
            p.line_to(22.0, 16.0);
            p.line_to(13.0, 22.0);
            p.close();
        });
        ic.fill(&tri, Ic::solid(Color::WHITE));
        ic.stroke(&tri, Color::WHITE, 1.6);
        ic.pm
    }

    pub fn film(size: u32) -> Pixmap {
        let (fg, ac) = colors();
        let mut ic = Ic::new(size);
        ic.stroke(&rrect(3.5, 6.5, 25.0, 19.0, 4.0), fg, W);
        let tri = path(|p| {
            p.move_to(13.5, 11.5);
            p.line_to(20.5, 16.0);
            p.line_to(13.5, 20.5);
            p.close();
        });
        ic.fill(&tri, Ic::solid(ac));
        ic.stroke(&tri, ac, 1.4);
        ic.pm
    }

    pub fn sliders(size: u32) -> Pixmap {
        let (fg, ac) = colors();
        let mut ic = Ic::new(size);
        for (i, k) in [11.0f32, 21.0, 15.0].into_iter().enumerate() {
            let y = 8.0 + i as f32 * 8.0;
            ic.stroke(&line(4.0, y, 28.0, y), fg, W);
            ic.fill(&PathBuilder::from_circle(k, y, 3.6), Ic::solid(ac));
        }
        ic.pm
    }

    pub fn folder(size: u32) -> Pixmap {
        let (fg, ac) = colors();
        let mut ic = Ic::new(size);
        let f = path(|p| {
            p.move_to(4.0, 9.0);
            p.quad_to(4.0, 6.5, 6.5, 6.5);
            p.line_to(12.5, 6.5);
            p.line_to(15.5, 9.5);
            p.line_to(25.5, 9.5);
            p.quad_to(28.0, 9.5, 28.0, 12.0);
            p.line_to(28.0, 23.5);
            p.quad_to(28.0, 26.0, 25.5, 26.0);
            p.line_to(6.5, 26.0);
            p.quad_to(4.0, 26.0, 4.0, 23.5);
            p.close();
        });
        ic.fill(&f, Ic::solid(with_alpha(ac, 0.28)));
        ic.stroke(&f, fg, W);
        ic.pm
    }

    pub fn note(size: u32) -> Pixmap {
        let (fg, ac) = colors();
        let mut ic = Ic::new(size);
        let stem = path(|p| {
            p.move_to(19.5, 22.0);
            p.line_to(19.5, 5.0);
            p.quad_to(26.0, 7.0, 26.5, 13.0);
        });
        ic.stroke(&stem, fg, W);
        let head = PathBuilder::from_oval(Rect::from_xywh(9.5, 18.0, 11.0, 8.0).unwrap());
        ic.fill(&head, Ic::solid(ac));
        ic.pm
    }

    pub fn scissors(size: u32) -> Pixmap {
        let (fg, ac) = colors();
        let mut ic = Ic::new(size);
        ic.stroke(&line(8.0, 4.0, 21.0, 20.5), fg, W);
        ic.stroke(&line(24.0, 4.0, 11.0, 20.5), fg, W);
        for cx in [9.0f32, 23.0] {
            ic.stroke(&PathBuilder::from_circle(cx, 24.0, 3.8), ac, W);
        }
        ic.pm
    }

    pub fn arrow(size: u32) -> Pixmap {
        let (fg, _) = colors();
        let mut ic = Ic::new(size);
        let a = path(|p| {
            p.move_to(9.0, 4.0);
            p.line_to(24.0, 18.0);
            p.line_to(17.0, 18.5);
            p.line_to(20.5, 26.0);
            p.line_to(17.5, 27.5);
            p.line_to(14.0, 20.0);
            p.line_to(9.0, 24.5);
            p.close();
        });
        ic.fill(&a, Ic::solid(fg));
        ic.stroke(&a, fg, 1.2);
        ic.pm
    }

    pub fn hand(size: u32) -> Pixmap {
        let (fg, _) = colors();
        let mut ic = Ic::new(size);
        for (x, top) in [(10.5f32, 9.0f32), (14.5, 5.5), (18.5, 6.5), (22.5, 10.0)] {
            ic.stroke(&line(x, top, x, 17.0), fg, W);
        }
        let palm = path(|p| {
            p.move_to(22.5, 15.0);
            p.line_to(22.5, 20.0);
            p.quad_to(22.5, 27.0, 16.0, 27.0);
            p.quad_to(11.5, 27.0, 9.5, 23.5);
            p.line_to(5.5, 17.0);
            p.quad_to(4.5, 15.0, 6.5, 14.5);
            p.quad_to(8.0, 14.3, 10.5, 18.0);
        });
        ic.stroke(&palm, fg, W);
        ic.pm
    }

    pub fn text_t(size: u32) -> Pixmap {
        let (_, ac) = colors();
        let mut ic = Ic::new(size);
        ic.stroke(&line(6.0, 7.0, 26.0, 7.0), ac, 3.4);
        ic.stroke(&line(16.0, 7.0, 16.0, 26.0), ac, 3.4);
        ic.pm
    }

    pub fn magnet(size: u32) -> Pixmap {
        let (fg, ac) = colors();
        let mut ic = Ic::new(size);
        let u = path(|p| {
            p.move_to(9.0, 11.0);
            p.line_to(9.0, 16.0);
            p.cubic_to(9.0, 26.0, 23.0, 26.0, 23.0, 16.0);
            p.line_to(23.0, 11.0);
        });
        ic.stroke(&u, ac, 5.0);
        for x in [9.0f32, 23.0] {
            ic.stroke(&line(x, 5.0, x, 8.0), fg, 5.0);
        }
        ic.pm
    }

    pub fn snap(size: u32) -> Pixmap {
        let (fg, ac) = colors();
        let mut ic = Ic::new(size);
        for x in [3.5f32, 18.5] {
            ic.stroke(&rrect(x, 10.0, 10.0, 12.0, 2.5), fg, W);
        }
        for y in [4.0f32, 12.0, 20.0] {
            ic.stroke(&line(16.0, y, 16.0, y + 5.0), ac, W);
        }
        ic.pm
    }
}

/// Writes `assets/mcut.ico` (the app icon in 16 .. 256 px) from `play_ball`:
/// `cargo test --release write_app_icon -- --ignored`.
#[cfg(test)]
mod app_icon {
    #[test]
    #[ignore]
    fn write_app_icon() {
        let sizes = [16u32, 20, 24, 32, 40, 48, 64, 128, 256];
        // One BMP image per size (BITMAPINFOHEADER, 32-bit BGRA bottom-up, then an AND mask).
        let mut images: Vec<Vec<u8>> = Vec::new();
        for &s in &sizes {
            let pm = super::play_ball(s, false);
            let d = pm.data();
            let mut img = Vec::new();
            let hdr = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
            hdr(&mut img, 40);
            hdr(&mut img, s);
            hdr(&mut img, s * 2);
            img.extend_from_slice(&1u16.to_le_bytes());
            img.extend_from_slice(&32u16.to_le_bytes());
            for _ in 0..6 {
                hdr(&mut img, 0);
            }
            for y in (0..s).rev() {
                for x in 0..s {
                    let o = ((y * s + x) * 4) as usize;
                    let a = d[o + 3] as u32;
                    // Straight (not premultiplied) colour.
                    let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a / 2) / a).min(255) as u8 };
                    img.extend_from_slice(&[un(d[o]), un(d[o + 1]), un(d[o + 2]), a as u8]);
                }
            }
            let row = s.div_ceil(32) * 4;
            img.extend(std::iter::repeat_n(0u8, (row * s) as usize));
            images.push(img);
        }
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0]);
        ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
        let mut offset = 6 + 16 * sizes.len() as u32;
        for (i, &s) in sizes.iter().enumerate() {
            let b = if s >= 256 { 0 } else { s as u8 };
            ico.extend_from_slice(&[b, b, 0, 0]);
            ico.extend_from_slice(&1u16.to_le_bytes());
            ico.extend_from_slice(&32u16.to_le_bytes());
            ico.extend_from_slice(&(images[i].len() as u32).to_le_bytes());
            ico.extend_from_slice(&offset.to_le_bytes());
            offset += images[i].len() as u32;
        }
        for img in &images {
            ico.extend_from_slice(img);
        }
        std::fs::create_dir_all("assets").unwrap();
        std::fs::write("assets/mcut.ico", ico).unwrap();
    }
}
