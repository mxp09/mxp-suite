//! Pinta con Direct2D por procesador sobre un mapa de bits con transparencia.
//! Sin tarjeta gráfica a propósito: cargar su controlador cuesta más memoria
//! que todo el programa.

use std::collections::HashMap;

use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};
use windows_numerics::{Matrix3x2, Vector2};

use crate::settings::Look;
use crate::wheel::{Wheel, BUBBLE, FAN, RING};

fn icon(name: &str) -> &'static str {
    match name {
        "convert" => "M4 12V9a3 3 0 0 1 3-3h13M17 3l3 3-3 3M20 12v3a3 3 0 0 1-3 3H4M7 21l-3-3 3-3",
        "compress" => "M5 9h4V5M3 3l6 6M5 15h4v4M3 21l6-6M19 9h-4V5M15 9l6-6M19 15h-4v4M15 15l6 6",
        "send" => "M10 14L21 3M21 3l-6.5 18-4-8-8-4z",
        "audio" => "M6 20a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM16 18a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM9 17V5l10-2v12M9 9l10-2",
        "text" => "M14 3v4a1 1 0 0 0 1 1h4M17 21H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h7l5 5v11a2 2 0 0 1-2 2zM9 12h6M9 16h6",
        "subs" => "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM7 15h5M15 15h2M7 11h2M12 11h5",
        "cut" => "M6 10a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 20a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM8.6 8.6L19 19M8.6 15.4L19 5",
        "more" => "M4 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0M11 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0M18 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0",
        "size" => "M4 8V5a1 1 0 0 1 1-1h3M16 4h3a1 1 0 0 1 1 1v3M20 16v3a1 1 0 0 1-1 1h-3M8 20H5a1 1 0 0 1-1-1v-3M9 9h6v6H9z",
        "rotate" => "M20 11a8 8 0 1 0-2 5.5M20 5v6h-6",
        "pin" => "M3 3l18 18M9.4 9.4a3 3 0 0 0 4.2 4.2M17.7 13.6A8 8 0 0 0 7.6 5M5.6 7.2a8 8 0 0 0 .8 9.5L12 21l3.6-3.2",
        "pdf" => "M7 3h7l5 5v11a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM14 3v5h5M12 11v6M9 14h6",
        "down" => "M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2M7 11l5 5 5-5M12 4v12",
        _ => "M12 6H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-6M11 13l9-9M15 4h5v5",
    }
}

#[derive(Debug, PartialEq)]
pub enum Seg { Move(f32, f32), Line(f32, f32), Arc { r: f32, large: bool, cw: bool, x: f32, y: f32 }, Close }

/// Lo justo de la sintaxis de trazos SVG para los iconos de arriba.
pub fn parse(d: &str) -> Vec<Seg> {
    let b = d.as_bytes();
    let (mut i, mut cmd, mut out) = (0, b'M', vec![]);
    let (mut x, mut y, mut sx, mut sy) = (0f32, 0f32, 0f32, 0f32);
    let num = |i: &mut usize| -> f32 {
        while b[*i] == b' ' || b[*i] == b',' { *i += 1; }
        let s = *i;
        let mut dot = false;
        if b[*i] == b'-' { *i += 1; }
        while *i < b.len() && (b[*i].is_ascii_digit() || (b[*i] == b'.' && !dot)) { dot |= b[*i] == b'.'; *i += 1; }
        d[s..*i].parse().expect("número del icono")
    };
    while i < b.len() {
        if b[i] == b' ' { i += 1; continue; }
        if b[i].is_ascii_alphabetic() { cmd = b[i]; i += 1; }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'M' => { x = ox + num(&mut i); y = oy + num(&mut i); (sx, sy) = (x, y); out.push(Seg::Move(x, y)); cmd = if rel { b'l' } else { b'L' }; }
            b'L' => { x = ox + num(&mut i); y = oy + num(&mut i); out.push(Seg::Line(x, y)); }
            b'H' => { x = ox + num(&mut i); out.push(Seg::Line(x, y)); }
            b'V' => { y = oy + num(&mut i); out.push(Seg::Line(x, y)); }
            b'A' => {
                let r = num(&mut i);
                num(&mut i); num(&mut i); // radio vertical (igual) y giro
                let (large, cw) = (num(&mut i) != 0.0, num(&mut i) != 0.0);
                x = ox + num(&mut i); y = oy + num(&mut i);
                out.push(Seg::Arc { r, large, cw, x, y });
            }
            b'Z' => { (x, y) = (sx, sy); out.push(Seg::Close); }
            c => unreachable!("trazo {} no admitido", c as char),
        }
    }
    out
}

fn rgb(c: u32, a: f32) -> D2D1_COLOR_F {
    let f = |s: u32| ((c >> s) & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: f(16), g: f(8), b: f(0), a }
}
/// `line`: el dorado de las líneas finas, oscuro en el tema claro para que se vea.
struct Palette { bg: u32, edge: u32, text: u32, dim: u32, gold: u32, ink: u32, line: u32, button: u32 }
fn palette(look: Look) -> Palette {
    let (gold, ink) = (0xffd633, 0x1a1400);
    match look {
        Look::Light => Palette { bg: 0xffffff, edge: 0x8f8b80, text: 0x1d1b16, dim: 0x68645a, gold, ink, line: 0x8a6400, button: 0xe9e6dd },
        Look::Dark => Palette { bg: 0x2a2822, edge: 0x7d7866, text: 0xf6f4ec, dim: 0xaaa698, gold, ink, line: gold, button: 0x4a463a },
        // Los colores que la persona eligió en Windows, sin los nuestros.
        Look::Contrast => {
            let c = |i| { let v = unsafe { GetSysColor(i) }; (v & 255) << 16 | v & 0xff00 | v >> 16 & 255 };
            let (bg, text, hi) = (c(COLOR_WINDOW), c(COLOR_WINDOWTEXT), c(COLOR_HIGHLIGHT));
            Palette { bg, edge: text, text, dim: text, gold: hi, ink: c(COLOR_HIGHLIGHTTEXT), line: hi, button: bg }
        }
    }
}

/// El aviso que sustituye a la rueda: progreso o resultado.
#[derive(Default)]
pub struct Pill { pub title: String, pub detail: String, pub progress: Option<f32>, pub buttons: Vec<&'static str>, pub hover: Option<usize>,
    /// Botón que pulsa Enter.
    pub focus: Option<usize>,
    /// Los botones llevan número: se pulsan con Alt + número.
    pub alt: bool, pub trim: Option<Trim> }

type Pixels = (Vec<u8>, u32, u32);
/// Elegir el tramo: dos asas sobre una tira de fotogramas o la onda y, si es
/// un video, el fotograma donde está el asa.
#[derive(Default)]
pub struct Trim { pub seconds: f64, pub range: [f64; 2], pub image: Option<Pixels>, pub video: bool, pub view: Option<Pixels>,
    /// Asa que mueven las flechas.
    pub active: usize }
pub const VIEW: (f32, f32) = (368.0, 207.0);
const TRACK: D2D_RECT_F = D2D_RECT_F { left: 26.0, top: EDGE + 40.0, right: PILL.0 - 26.0, bottom: EDGE + 92.0 };
pub const TRACK_SIZE: (f32, f32) = (TRACK.right - TRACK.left, TRACK.bottom - TRACK.top);

impl Trim {
    /// Lo que baja la tira para dejar sitio al fotograma.
    fn drop(&self) -> f32 { if self.video { VIEW.1 + 10.0 } else { 0.0 } }
    fn track(&self) -> D2D_RECT_F { D2D_RECT_F { top: TRACK.top + self.drop(), bottom: TRACK.bottom + self.drop(), ..TRACK } }
    fn x(&self, t: f64) -> f32 { TRACK.left + (t / self.seconds) as f32 * TRACK_SIZE.0 }
    /// Asa más cercana a ese punto de la tira.
    pub fn grab(&self, x: f32, y: f32) -> Option<usize> {
        let d = self.range.map(|t| (self.x(t) - x).abs());
        let t = self.track();
        ((t.top - 8.0..=t.bottom + 8.0).contains(&y) && x > 8.0 && x < PILL.0 - 8.0).then_some((d[1] < d[0]) as usize)
    }
    pub fn drag(&mut self, i: usize, x: f32) { self.set(i, ((x - TRACK.left) / TRACK_SIZE.0) as f64 * self.seconds); }
    pub fn set(&mut self, i: usize, t: f64) {
        let gap = 0.1f64.min(self.seconds);
        self.range[i] = if i == 0 { t.clamp(0.0, (self.range[1] - gap).max(0.0)) } else { t.clamp((self.range[0] + gap).min(self.seconds), self.seconds) };
    }
}
pub fn clock(t: f64) -> String {
    let d = (t * 10.0).round() as u64;
    let (m, s) = (d / 600, format!("{:02},{}", d / 10 % 60, d % 10));
    if m >= 60 { format!("{}:{:02}:{s}", m / 60, m % 60) } else { format!("{m}:{s}") }
}
pub const PILL: (f32, f32) = (420.0, 60.0);
const EDGE: f32 = 14.0; // sitio para la sombra

impl Pill {
    pub fn canvas(&self) -> (f32, f32) { (PILL.0, self.height() + EDGE * 2.0) }
    fn height(&self) -> f32 {
        if let Some(t) = &self.trim { return 146.0 + t.drop(); }
        if !self.tall() { return PILL.1; }
        36.0 + self.lines() * 17.0 + if self.progress.is_some() { 14.0 } else { 0.0 } + if self.buttons.is_empty() { 10.0 } else { 46.0 }
    }
    /// Lo que no cabe en una línea junto a los botones va en varias, con los botones debajo.
    fn tall(&self) -> bool {
        self.trim.is_none() && (self.buttons.len() > 2 || self.progress.is_some() && !self.detail.is_empty() || self.detail.contains('\n') || self.detail.chars().count() > if self.buttons.is_empty() { 58 } else if self.alt { 29 } else { 32 })
    }
    fn lines(&self) -> f32 { self.detail.split('\n').map(|l| l.chars().count().div_ceil(60).max(1)).sum::<usize>().min(8) as f32 }
    /// Botones de derecha a izquierda, en píxeles lógicos del lienzo.
    fn rect(&self, i: usize) -> D2D_RECT_F {
        let width = |b: &str| b.chars().count() as f32 * 7.2 + if self.alt { 38.0 } else { 24.0 };
        let right = PILL.0 - EDGE - 12.0 - self.buttons[i + 1..].iter().map(|b| width(b) + 6.0).sum::<f32>();
        let mid = EDGE + if self.trim.is_some() || self.tall() { self.height() - 26.0 } else { PILL.1 / 2.0 };
        D2D_RECT_F { left: right - width(self.buttons[i]), top: mid - 15.0, right, bottom: mid + 15.0 }
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.buttons.len()).find(|&i| { let r = self.rect(i); x >= r.left && x <= r.right && y >= r.top && y <= r.bottom })
    }
}

pub struct Canvas {
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    shadow: ID2D1RadialGradientBrush,
    round: ID2D1StrokeStyle,
    icons: HashMap<&'static str, ID2D1PathGeometry>,
    d2: ID2D1Factory,
    dw: IDWriteFactory,
    font: IDWriteTextFormat,
    tag: IDWriteTextFormat,
    left: IDWriteTextFormat,
    small: IDWriteTextFormat,
    tiny: IDWriteTextFormat,
    para: IDWriteTextFormat,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    pal: Palette,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

impl Canvas {
    pub fn new(size: (f32, f32), scale: f32, look: Look) -> Result<Self> {
        unsafe {
            let (w, h) = ((size.0 * scale).ceil() as i32, (size.1 * scale).ceil() as i32);
            let d2: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let rt = d2.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0, dpiY: 96.0, ..Default::default()
            })?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&rgb(0, 1.0), None)?;
            let stop = |position, a| D2D1_GRADIENT_STOP { position, color: rgb(0, a) };
            let stops = rt.CreateGradientStopCollection(&[stop(0.0, 0.3), stop(0.66, 0.22), stop(0.82, 0.06), stop(1.0, 0.0)], D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            let shadow = rt.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { X: 0.0, Y: 4.0 }, gradientOriginOffset: Vector2::default(), radiusX: BUBBLE + 11.0, radiusY: BUBBLE + 11.0 }, None, &stops)?;
            let round = d2.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() }, None)?;
            let format = |size, weight, align| -> Result<IDWriteTextFormat> {
                let f = dw.CreateTextFormat(w!("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("es"))?;
                f.SetTextAlignment(align)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let dots = dw.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dots)?;
                Ok(f)
            };
            let font = format(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let tag = format(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let left = format(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING)?;
            let small = format(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING)?;

            let tiny = format(11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let para = format(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING)?;
            para.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            para.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;

            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(dc, bmp.into());
            Ok(Canvas { rt, brush, shadow, round, icons: HashMap::new(), d2, dw, font, tag, left, small, tiny, para, dc, bmp, old, bits: bits as _, w, h, scale, pal: palette(look) })
        }
    }

    fn frame(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        unsafe {
            self.rt.BindDC(self.dc, &RECT { left: 0, top: 0, right: self.w, bottom: self.h })?;
            self.rt.BeginDraw();
            self.rt.Clear(Some(&rgb(0, 0.0)));
            let r = f(self);
            self.rt.EndDraw(None, None)?;
            r
        }
    }
    fn ink(&self, c: u32, a: f32) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&rgb(c, a)); }
        &self.brush
    }
    fn at(&self, x: f32, y: f32, s: f32, base: &Matrix3x2) {
        unsafe { self.rt.SetTransform(&(Matrix3x2::scale(s, s) * Matrix3x2::translation(x, y) * *base)); }
    }
    fn text(&self, s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: u32, a: f32) {
        let t: Vec<u16> = s.encode_utf16().collect();
        unsafe { self.rt.DrawText(&t, f, &r, self.ink(c, a), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL); }
    }
    fn icon(&mut self, name: &'static str) -> Result<ID2D1PathGeometry> {
        if let Some(g) = self.icons.get(name) { return Ok(g.clone()); }
        unsafe {
            let g = self.d2.CreatePathGeometry()?;
            let s = g.Open()?;
            let mut open = false;
            for seg in parse(icon(name)) {
                match seg {
                    Seg::Move(x, y) => { if open { s.EndFigure(D2D1_FIGURE_END_OPEN); } s.BeginFigure(Vector2 { X: x, Y: y }, D2D1_FIGURE_BEGIN_HOLLOW); open = true; }
                    Seg::Line(x, y) => s.AddLine(Vector2 { X: x, Y: y }),
                    Seg::Arc { r, large, cw, x, y } => s.AddArc(&D2D1_ARC_SEGMENT {
                        point: Vector2 { X: x, Y: y }, size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0,
                        sweepDirection: if cw { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    }),
                    Seg::Close => { s.EndFigure(D2D1_FIGURE_END_CLOSED); open = false; }
                }
            }
            if open { s.EndFigure(D2D1_FIGURE_END_OPEN); }
            s.Close()?;
            self.icons.insert(name, g.clone());
            Ok(g)
        }
    }

    fn width(&self, s: &str, f: &IDWriteTextFormat) -> Result<f32> {
        let t: Vec<u16> = s.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { self.dw.CreateTextLayout(&t, f, 1000.0, 30.0)?.GetMetrics(&mut m)?; }
        Ok(m.width)
    }
    /// Etiqueta con fondo propio: se lee sobre cualquier cosa que haya detrás.
    fn label(&self, s: &str, f: &IDWriteTextFormat, y: f32, h: f32, max: f32, on: bool) -> Result<()> {
        let half = (self.width(s, f)? / 2.0 + h * 0.4).min(max);
        let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: -half, top: y - h / 2.0, right: half, bottom: y + h / 2.0 }, radiusX: h / 2.0, radiusY: h / 2.0 };
        unsafe {
            self.rt.FillRoundedRectangle(&rr, self.ink(if on { self.pal.gold } else { self.pal.bg }, 1.0));
            if !on { self.rt.DrawRoundedRectangle(&rr, self.ink(self.pal.edge, 1.0), 1.0, None); }
        }
        self.text(s, f, D2D_RECT_F { left: -half + 4.0, top: y - h / 2.0, right: half - 4.0, bottom: y + h / 2.0 - 1.0 }, if on { self.pal.ink } else { self.pal.text }, 1.0);
        Ok(())
    }

    /// Un botón redondo centrado en el origen de la transformación actual.
    fn bubble(&self, on: bool, usual: bool, a: f32) {
        let e = |r| D2D1_ELLIPSE { point: Vector2::default(), radiusX: r, radiusY: r };
        unsafe {
            self.shadow.SetOpacity(a);
            self.rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: 0.0, Y: 4.0 }, ..e(BUBBLE + 11.0) }, &self.shadow);
            self.rt.FillEllipse(&e(BUBBLE), self.ink(if on { self.pal.gold } else { self.pal.bg }, a));
            if !on { self.rt.DrawEllipse(&e(BUBBLE - 0.5), self.ink(if usual { self.pal.line } else { self.pal.edge }, a), if usual { 2.0 } else { 1.0 }, None); }
        }
    }

    pub fn wheel(&mut self, wh: &Wheel) -> Result<()> {
        self.frame(|c| unsafe {
            let s = c.scale * (0.8 + 0.2 * wh.show.v);
            let base = Matrix3x2::scale(s, s) * Matrix3x2::translation(c.w as f32 / 2.0, c.h as f32 / 2.0);
            let usual = if wh.sub.is_none() { wh.target_sub() } else { None };
            // Primero los abanicos, para que nazcan desde detrás de su botón.
            for (i, n) in wh.nodes.iter().enumerate() {
                let Some(f) = n.fan.as_ref().filter(|f| f.show.v > 0.02) else { continue };
                let (q, on) = (f.show.v.min(1.0), wh.hot == Some(i));
                for (j, b) in f.angles.iter().enumerate() {
                    let (r, ang) = (RING + (FAN - RING) * q, n.angle + (b - n.angle) * q);
                    c.at(ang.cos() * r, ang.sin() * r, 0.6 + 0.4 * q + 0.18 * f.hover[j].v, &base);
                    let sel = on && wh.sub == Some(j);
                    c.bubble(sel, on && usual == Some(j), q);
                    let short = wh.items[i].subs[j].short;
                    c.text(short, if short.len() > 7 { &c.tiny } else { &c.font }, D2D_RECT_F { left: -29.0, top: -12.0, right: 29.0, bottom: 11.0 }, if sel { c.pal.ink } else { c.pal.text }, q);
                    if wh.keys && wh.pinned && on { c.label(&(j + 1).to_string(), &c.tag, -BUBBLE, 15.0, 20.0, sel)?; }
                }
            }
            for (i, n) in wh.nodes.iter().enumerate() {
                let on = wh.hot == Some(i);
                let z = 1.0 + 0.24 * n.hover.v;
                let (x, y) = (n.angle.cos() * n.radius.v, n.angle.sin() * n.radius.v);
                c.at(x, y, z, &base);
                c.bubble(on, false, 1.0);
                let g = c.icon(wh.items[i].icon)?;
                c.at(x - 12.0 * z, y - 12.0 * z, z, &base);
                c.rt.DrawGeometry(&g, c.ink(if on { c.pal.ink } else { c.pal.text }, 1.0), 1.8, &c.round);
            }
            // Los nombres, encima de todos los botones.
            for (i, n) in wh.nodes.iter().enumerate() {
                let z = 1.0 + 0.24 * n.hover.v;
                c.at(n.angle.cos() * n.radius.v, n.angle.sin() * n.radius.v, 1.0, &base);
                let name = if wh.keys && !wh.pinned { format!("{}  {}", i + 1, wh.items[i].name) } else { wh.items[i].name.into() };
                c.label(&name, &c.tag, BUBBLE * z + 8.0, 18.0, 62.0, wh.hot == Some(i))?;
            }
            // Lo que va a pasar, en el centro.
            c.rt.SetTransform(&base);
            // Con seis opciones, los nombres de arriba bajan casi hasta el centro.
            let y = if wh.items.len() == 6 { 9.0 } else { 0.0 };
            c.label(&wh.label(), &c.font, y, 30.0, 76.0, false)?;
            Ok(())
        })
    }

    pub fn pill(&mut self, p: &Pill) -> Result<()> {
        self.frame(|c| unsafe {
            c.rt.SetTransform(&Matrix3x2::scale(c.scale, c.scale));
            let tall = p.height();
            let body = |g: f32, dy: f32| D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: 6.0 - g, top: EDGE - g + dy, right: PILL.0 - 6.0 + g, bottom: EDGE + tall + g + dy }, radiusX: 24.0 + g, radiusY: 24.0 + g };
            for g in 0..6 { c.rt.FillRoundedRectangle(&body(g as f32, 3.0), c.ink(0, 0.05)); }
            c.rt.FillRoundedRectangle(&body(0.0, 0.0), c.ink(c.pal.bg, 1.0));
            c.rt.DrawRoundedRectangle(&body(-0.5, 0.0), c.ink(c.pal.edge, 1.0), 1.0, None);
            if let Some(t) = &p.trim { c.trim(t)?; }
            let deep = p.tall();
            let right = if p.trim.is_some() || p.buttons.is_empty() || deep { PILL.0 - 24.0 } else { p.rect(0).left - 10.0 };
            let line = |top: f32| D2D_RECT_F { left: 24.0, top: EDGE + top, right, bottom: EDGE + top + 20.0 };
            c.text(&p.title, &c.left, line(if p.progress.is_some() && !deep { 13.0 } else { 10.0 }), c.pal.text, 1.0);
            if let Some(q) = p.progress {
                let y = EDGE + if deep { 36.0 + p.lines() * 17.0 } else { 38.0 };
                let bar = |to: f32| D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: 24.0, top: y, right: to, bottom: y + 6.0 }, radiusX: 3.0, radiusY: 3.0 };
                c.rt.FillRoundedRectangle(&bar(right), c.ink(c.pal.button, 1.0));
                if q > 0.0 { c.rt.FillRoundedRectangle(&bar(24.0 + (right - 24.0) * q), c.ink(c.pal.line, 1.0)); }
            }
            if deep {
                c.text(&p.detail, &c.para, D2D_RECT_F { left: 24.0, top: EDGE + 32.0, right: PILL.0 - 24.0, bottom: EDGE + 34.0 + p.lines() * 17.0 }, c.pal.dim, 1.0);
            } else if p.trim.is_none() && p.progress.is_none() {
                c.text(&p.detail, &c.small, line(29.0), c.pal.dim, 1.0);
            }
            for (i, b) in p.buttons.iter().enumerate() {
                let r = p.rect(i);
                let (on, rr) = (p.hover == Some(i), D2D1_ROUNDED_RECT { rect: r, radiusX: 15.0, radiusY: 15.0 });
                c.rt.FillRoundedRectangle(&rr, c.ink(if on { c.pal.gold } else { c.pal.button }, 1.0));
                let ring = on || p.focus == Some(i);
                c.rt.DrawRoundedRectangle(&rr, c.ink(if ring { c.pal.text } else { c.pal.edge }, 1.0), if ring { 2.0 } else { 1.0 }, None);
                c.text(&if p.alt { format!("{}  {b}", i + 1) } else { b.to_string() }, &c.font, r, if on { c.pal.ink } else { c.pal.text }, 1.0);
            }
            Ok(())
        })
    }

    fn picture(&self, (px, w, h): &Pixels, to: &D2D_RECT_F) -> Result<()> {
        unsafe {
            let bmp = self.rt.CreateBitmap(D2D_SIZE_U { width: *w, height: *h }, Some(px.as_ptr() as _), w * 4, &D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0,
            })?;
            self.rt.DrawBitmap(&bmp, Some(to), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
        Ok(())
    }

    fn trim(&self, t: &Trim) -> Result<()> {
        let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: r, radiusX: k, radiusY: k };
        let (track, p) = (t.track(), &self.pal);
        unsafe {
            if t.video {
                let view = D2D_RECT_F { left: TRACK.left, top: EDGE + 36.0, right: TRACK.left + VIEW.0, bottom: EDGE + 36.0 + VIEW.1 };
                self.rt.FillRectangle(&view, self.ink(0, 1.0));
                if let Some(v) = &t.view { self.picture(v, &view)?; }
            }
            self.rt.FillRectangle(&track, self.ink(p.button, 1.0));
            if let Some(i) = &t.image { self.picture(i, &track)?; }
            let (a, b) = (t.x(t.range[0]), t.x(t.range[1]));
            for (l, r) in [(track.left, a), (b, track.right)] { self.rt.FillRectangle(&D2D_RECT_F { left: l, right: r, ..track }, self.ink(p.bg, 0.72)); }
            self.rt.DrawRectangle(&D2D_RECT_F { left: a, right: b, ..track }, self.ink(p.line, 1.0), 2.0, None);
            for (i, x) in [a, b].into_iter().enumerate() {
                let g = if t.active == i { 2.0 } else { 0.0 };
                let h = round(D2D_RECT_F { left: x - 7.0 - g, top: track.top - 5.0 - g, right: x + 7.0 + g, bottom: track.bottom + 5.0 + g }, 4.0);
                self.rt.FillRoundedRectangle(&h, self.ink(p.gold, 1.0));
                self.rt.DrawRoundedRectangle(&h, self.ink(if t.active == i { p.text } else { p.ink }, 1.0), 1.0 + g, None);
                self.rt.FillRectangle(&D2D_RECT_F { left: x - 0.75, top: track.top + 17.0, right: x + 0.75, bottom: track.bottom - 17.0 }, self.ink(p.ink, 1.0));
            }
        }
        let s = format!("{}  –  {}   ·   dura {}", clock(t.range[0]), clock(t.range[1]), clock(t.range[1] - t.range[0]));
        self.text(&s, &self.small, D2D_RECT_F { left: 26.0, top: track.bottom + 18.0, right: 260.0, bottom: track.bottom + 38.0 }, p.dim, 1.0);
        Ok(())
    }

    /// Pasa lo pintado a la ventana, centrado en (x, y) de la pantalla.
    pub fn present(&self, hwnd: HWND, x: i32, y: i32, alpha: f32) -> Result<()> {
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        unsafe {
            UpdateLayeredWindow(hwnd, None, Some(&POINT { x: x - self.w / 2, y: y - self.h / 2 }), Some(&SIZE { cx: self.w, cy: self.h }), Some(self.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA)
        }
    }

    /// Guarda lo pintado sobre un fondo liso (BMP), para revisarlo sin abrir la rueda.
    pub fn save(&self, path: &str, back: u32) -> std::io::Result<()> {
        let px = unsafe { let _ = GdiFlush(); std::slice::from_raw_parts(self.bits, (self.w * self.h) as usize) };
        let mut o = vec![b'B', b'M'];
        for v in [54 + px.len() as u32 * 4, 0, 54, 40, self.w as u32, (-self.h) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] { o.extend(v.to_le_bytes()); }
        for p in px {
            let a = p >> 24;
            let ch = |s: u32| (((p >> s) & 255) + ((back >> s) & 255) * (255 - a) / 255).min(255) << s;
            o.extend((ch(0) | ch(8) | ch(16) | 0xff00_0000).to_le_bytes());
        }
        std::fs::write(path, o)
    }
}

pub fn message(title: &str, body: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
    unsafe { MessageBoxW(None, &HSTRING::from(body), &HSTRING::from(title), MB_ICONERROR); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_inside_its_box() {
        use crate::wheel::Kind::*;
        // Contraste mínimo de las normas de accesibilidad (WCAG): 4,5 para texto y 3 para lo demás.
        let lum = |c: u32| [(16, 0.2126), (8, 0.7152), (0, 0.0722)].iter().map(|(s, k)| { let v = ((c >> s) & 255) as f32 / 255.0; k * if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }).sum::<f32>();
        let ratio = |a: u32, b: u32| { let (a, b) = (lum(a) + 0.05, lum(b) + 0.05); if a > b { a / b } else { b / a } };
        for look in [Look::Light, Look::Dark] {
            let p = palette(look);
            for (a, b, min) in [(p.text, p.bg, 4.5), (p.dim, p.bg, 4.5), (p.text, p.button, 4.5), (p.ink, p.gold, 4.5), (p.line, p.button, 3.0), (p.edge, p.bg, 3.0), (p.line, p.bg, 3.0)] { assert!(ratio(a, b) >= min, "{look:?} {a:06x} sobre {b:06x}: {}", ratio(a, b)); }
        }
        for k in [Video, Audio, Image, Mixed, Link] {
            for it in [crate::wheel::menu(k, 1, false), crate::wheel::menu(k, 1, true)].concat() {
                for s in parse(icon(it.icon)) {
                    if let Seg::Move(x, y) | Seg::Line(x, y) | Seg::Arc { x, y, .. } = s { assert!((0.0..=24.0).contains(&x) && (0.0..=24.0).contains(&y), "{} {s:?}", it.icon); }
                }
            }
        }
        let mut t = Trim { seconds: 90.0, range: [0.0, 90.0], ..Default::default() };
        t.set(0, 200.0);
        assert!((t.range[0] - 89.9).abs() < 1e-6);
        t.set(1, -5.0);
        assert!((t.range[1] - 90.0).abs() < 1e-6);
        assert_eq!((clock(3725.46), clock(9.96)), ("1:02:05,5".into(), "0:10,0".into()));
        assert_eq!(parse("M1 2l3-1 1 1z"), [Seg::Move(1.0, 2.0), Seg::Line(4.0, 1.0), Seg::Line(5.0, 2.0), Seg::Close]);
    }
}
