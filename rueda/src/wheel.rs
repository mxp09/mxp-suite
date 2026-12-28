//! La rueda sin dibujo ni Windows: qué opciones hay, cuál señala el cursor y
//! cómo se mueve todo. Medidas en píxeles lógicos desde el centro.

use std::f32::consts::{PI, TAU};
use std::path::PathBuf;

use mxp_core::media::{extra::Extra, media_type, MediaType};

pub const DEAD: f32 = 40.0; // dentro de este radio no hay nada elegido
pub const OUT: f32 = 148.0; // a partir de aquí se eligen variantes
pub const RING: f32 = 114.0;
pub const FAN: f32 = 192.0;
pub const BUBBLE: f32 = 29.0;
pub const REACH: f32 = 232.0; // hueco que necesita alrededor
const STEP: f32 = 0.34;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
    Image,
    /// Videos y audios juntos.
    Sound,
    Mixed,
    /// Nada seleccionado y un enlace copiado.
    Link,
}

/// `None` si hay algún archivo con el que no se puede hacer nada.
pub fn kind(files: &[PathBuf]) -> Option<Kind> {
    let mut all = files.iter().map(|f| {
        media_type(f).map(|t| match t { MediaType::Video => Kind::Video, MediaType::Audio => Kind::Audio, MediaType::Image => Kind::Image })
    });
    let first = all.next()??;
    all.try_fold(first, |k, t| {
        let t = t?;
        Some(match (k, t) {
            _ if k == t => k,
            (Kind::Video | Kind::Audio | Kind::Sound, Kind::Video | Kind::Audio) => Kind::Sound,
            _ => Kind::Mixed,
        })
    })
}

/// Qué hacer. Todo menos `Cut` y `Suite` se ejecuta en `job.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Format(&'static str),
    Level(&'static str),
    Fit(u32),
    Fix(Extra),
    /// Transcribir a esa extensión.
    Text(&'static str),
    Subtitle,
    Pdf,
    Cut,
    Suite,
    /// Descargar el enlace con esa calidad.
    GetVideo(u32),
    GetAudio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action { pub name: &'static str, pub short: &'static str, pub act: Act }
impl Action {
    /// El nombre, avisando si un PNG va a cambiar de formato.
    pub fn told(&self, png: bool) -> String { if png && matches!(self.act, Act::Level(_)) { format!("{} (WebP)", self.name) } else { self.name.into() } }
}

#[derive(Clone, Copy)]
pub struct Item {
    pub name: &'static str,
    pub icon: &'static str,
    /// Variantes en abanico. La más usada va en el centro: es el gesto recto.
    pub subs: &'static [Action],
    /// Hay que elegir una variante a propósito; soltar encima no hace nada.
    pub pick: bool,
}

const fn a(name: &'static str, short: &'static str, act: Act) -> Action { Action { name, short, act } }
const fn it(name: &'static str, icon: &'static str, subs: &'static [Action]) -> Item { Item { name, icon, subs, pick: false } }

const TEXT: Item = it("Transcribir", "text", &[a("Subtítulos SRT", "SRT", Act::Text("srt")), a("Transcribir a texto", "TXT", Act::Text("txt")), a("Transcribir a Word", "Word", Act::Text("docx"))]);
const CUT: Item = it("Cortar", "cut", &[a("Cortar un tramo", "", Act::Cut)]);
const COMPRESS: Item = it("Comprimir", "compress", &[a("Que pese menos", "Menos", Act::Level("high")), a("Buena calidad", "Buena", Act::Level("medium")), a("Lo mínimo posible", "Mínimo", Act::Level("extreme"))]);

const VIDEO: &[Item] = &[
    it("Convertir", "convert", &[a("Convertir a WebM", "WebM", Act::Format("webm")), a("Convertir a MOV", "MOV", Act::Format("mov")), a("Convertir a MP4", "MP4", Act::Format("mp4")), a("Convertir a MKV", "MKV", Act::Format("mkv")), a("Convertir a GIF", "GIF", Act::Format("gif"))]),
    // Correo: el tope suele ser 25 MB, pero un adjunto engorda un tercio al enviarse.
    it("Para enviar", "send", &[a("Discord: 10 MB", "Discord", Act::Fit(10)), a("WhatsApp: 16 MB", "WhatsApp", Act::Fit(16)), a("Correo: 18 MB", "Correo", Act::Fit(18))]),
    TEXT,
    it("Audio MP3", "audio", &[a("Sacar audio en WAV", "WAV", Act::Format("wav")), a("Sacar audio en MP3", "MP3", Act::Format("mp3")), a("Sacar audio en M4A", "M4A", Act::Format("m4a"))]),
    Item { name: "Más", icon: "more", subs: &[a("Quitar el sonido", "Mudo", Act::Fix(Extra::Mute)), a("Guardar fotograma", "Foto", Act::Fix(Extra::Frame)), a("Girar 90°", "Girar", Act::Fix(Extra::Rotate))], pick: true },
    it("Subtitular", "subs", &[a("Incrustar subtítulos", "", Act::Subtitle)]),
    CUT,
    it("Comprimir", "compress", &[a("Comprimir a 720p", "720p", Act::Level("high")), a("Buena calidad", "Buena", Act::Level("medium")), a("Comprimir a 480p", "480p", Act::Level("extreme"))]),
];
const AUDIO: &[Item] = &[
    it("Convertir", "convert", &[a("Convertir a WAV", "WAV", Act::Format("wav")), a("Convertir a MP3", "MP3", Act::Format("mp3")), a("Convertir a M4A", "M4A", Act::Format("m4a")), a("Convertir a FLAC", "FLAC", Act::Format("flac"))]),
    TEXT, CUT, COMPRESS,
];
const IMAGE: &[Item] = &[
    it("Convertir", "convert", &[a("Convertir a PNG", "PNG", Act::Format("png")), a("Convertir a JPG", "JPG", Act::Format("jpg")), a("Convertir a WebP", "WebP", Act::Format("webp")), a("Convertir a AVIF", "AVIF", Act::Format("avif"))]),
    it("Tamaño", "size", &[a("A la mitad", "50 %", Act::Fix(Extra::Half)), a("Lado de 1920 px", "1920", Act::Fix(Extra::Long(1920))), a("Lado de 1080 px", "1080", Act::Fix(Extra::Long(1080)))]),
    it("Girar", "rotate", &[a("Girar 90°", "", Act::Fix(Extra::Rotate))]),
    it("PDF", "pdf", &[a("Guardar en un PDF", "", Act::Pdf)]),
    it("Sin ubicación", "pin", &[a("Quitar ubicación", "", Act::Fix(Extra::Clean))]),
    COMPRESS,
];
const SOUND: &[Item] = &[it("A MP3", "audio", &[a("Convertir a MP3", "", Act::Format("mp3"))]), TEXT, COMPRESS];
const MIXED: &[Item] = &[COMPRESS, it("MXP Suite", "open", &[a("Abrir MXP Suite", "", Act::Suite)])];
const LINK: &[Item] = &[
    it("Video", "down", &[a("Descargar en 720p", "720p", Act::GetVideo(720)), a("Descargar en 1080p", "1080p", Act::GetVideo(1080)), a("Descargar en 4K", "4K", Act::GetVideo(2160))]),
    it("MP3", "audio", &[a("Descargar en MP3", "", Act::GetAudio)]),
    TEXT,
];

/// Modo sencillo: pocas opciones, dichas con palabras de la calle.
const EASY_TEXT: Item = it("Pasar a texto", "text", &[a("Escribir lo que dice", "", Act::Text("txt"))]);
const EASY_SMALL: Item = it("Que pese menos", "compress", &[a("Que pese menos", "", Act::Level("medium"))]);
const EASY_VIDEO: &[Item] = &[
    it("Para WhatsApp", "send", &[a("Que quepa en WhatsApp", "", Act::Fit(16))]), EASY_TEXT,
    it("Solo el sonido", "audio", &[a("Guardar solo el sonido", "", Act::Format("mp3"))]), CUT,
];
const EASY_AUDIO: &[Item] = &[EASY_TEXT, CUT, EASY_SMALL];
const EASY_IMAGE: &[Item] = &[
    EASY_SMALL, it("Hacer un PDF", "pdf", &[a("Hacer un PDF", "", Act::Pdf)]),
    it("Girar", "rotate", &[a("Girar la foto", "", Act::Fix(Extra::Rotate))]), it("Más pequeña", "size", &[a("Foto más pequeña", "", Act::Fix(Extra::Long(1080)))]),
];
const EASY_LINK: &[Item] = &[it("Bajar video", "down", &[a("Bajar el video", "", Act::GetVideo(720))]), it("Bajar música", "audio", &[a("Bajar solo el sonido", "", Act::GetAudio)])];

/// Lo que la rueda sabe tratar; el resto de la selección se deja en paz.
pub fn usable(files: Vec<PathBuf>) -> Vec<PathBuf> { files.into_iter().filter(|f| media_type(f).is_some()).collect() }

pub fn menu(k: Kind, files: usize, easy: bool) -> Vec<Item> {
    let all = if easy {
        match k { Kind::Video => EASY_VIDEO, Kind::Audio | Kind::Sound => EASY_AUDIO, Kind::Image => EASY_IMAGE, Kind::Mixed => MIXED, Kind::Link => EASY_LINK }
    } else { match k { Kind::Video => VIDEO, Kind::Audio => AUDIO, Kind::Image => IMAGE, Kind::Sound => SOUND, Kind::Mixed => MIXED, Kind::Link => LINK } };
    // Un corte necesita ver un archivo concreto: con varios no se ofrece.
    all.iter().filter(|i| files < 2 || i.subs[0].act != Act::Cut).copied().collect()
}

/// Muelle sin rebote. Parte del valor que se ve, así se puede interrumpir.
#[derive(Clone, Copy)]
pub struct Spring { pub v: f32, pub to: f32, speed: f32, k: f32, c: f32 }

impl Spring {
    pub fn new(v: f32, response: f32, damping: f32) -> Self {
        Spring { v, to: v, speed: 0.0, k: (TAU / response).powi(2), c: 2.0 * TAU * damping / response }
    }
    fn step(&mut self, dt: f32) {
        let n = (dt / 0.004).ceil().max(1.0) as u32; // siempre termina, venga el tiempo que venga
        let h = dt / n as f32;
        for _ in 0..n {
            self.speed += (self.k * (self.to - self.v) - self.c * self.speed) * h;
            self.v += self.speed * h;
        }
        if self.still() { (self.v, self.speed) = (self.to, 0.0); }
    }
    fn still(&self) -> bool { (self.to - self.v).abs() < 0.002 && self.speed.abs() < 0.02 }
}

pub struct Fan { pub angles: Vec<f32>, pub hover: Vec<Spring>, pub show: Spring }
pub struct Node { pub angle: f32, pub hover: Spring, pub radius: Spring, pub fan: Option<Fan> }

pub struct Wheel {
    pub items: Vec<Item>,
    pub nodes: Vec<Node>,
    pub title: String,
    pub hot: Option<usize>,
    pub sub: Option<usize>,
    pub show: Spring,
    pub closing: bool,
    /// Fija en pantalla: se elige con clic o teclado, y se ven los números.
    pub keys: bool,
    /// Dentro de las variantes de la opción señalada (teclado o primer clic).
    pub pinned: bool,
    /// Sin animaciones.
    pub still: bool,
    /// El título dice algo que hay que ver (de dónde viene el enlace, qué se deja fuera).
    pub tell: bool,
    /// Hay algún PNG: al comprimirlo sale en WebP, y se avisa antes.
    pub webp: bool,
    /// Último sitio del cursor que se tuvo en cuenta.
    last: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key { Left, Right, Level, Num(usize) }

/// Ángulo por el que saldría del círculo de las variantes quien va de `p` hacia `d`.
fn heading(p: (f32, f32), d: (f32, f32)) -> Option<f32> {
    let (a, b, c) = (d.0 * d.0 + d.1 * d.1, p.0 * d.0 + p.1 * d.1, p.0 * p.0 + p.1 * p.1 - FAN * FAN);
    let root = b * b - a * c;
    if a < 1.0 || root < 0.0 { return None; }
    let t = (root.sqrt() - b) / a;
    (t > 0.0).then(|| (p.1 + d.1 * t).atan2(p.0 + d.0 * t))
}

pub fn norm(a: f32) -> f32 { (a + PI).rem_euclid(TAU) - PI }
fn main_sub(n: usize) -> usize { (n - 1) / 2 }

impl Wheel {
    pub fn new(items: Vec<Item>, title: String) -> Self {
        let step = TAU / items.len() as f32;
        let nodes = items.iter().enumerate().map(|(i, it)| {
            let angle = -PI / 2.0 + i as f32 * step;
            let n = it.subs.len();
            let fan = (n > 1).then(|| Fan {
                angles: (0..n).map(|j| angle + (j as f32 - main_sub(n) as f32) * STEP).collect(),
                hover: vec![Spring::new(0.0, 0.13, 1.0); n],
                show: Spring::new(0.0, 0.2, 1.0),
            });
            let mut radius = Spring::new(30.0, 0.26, 0.85);
            radius.to = RING;
            Node { angle, hover: Spring::new(0.0, 0.2, 1.0), radius, fan }
        }).collect();
        let mut show = Spring::new(0.0, 0.2, 1.0);
        show.to = 1.0;
        Wheel { items, nodes, title, hot: None, sub: None, show, closing: false, keys: false, pinned: false, still: false, tell: false, webp: false, last: (0.0, 0.0) }
    }

    /// Solo cuenta la dirección: no hace falta puntería.
    pub fn aim(&mut self, x: f32, y: f32) {
        let (from, step) = (self.last, (x - self.last.0, y - self.last.1));
        // Quieto (o temblando) no cambia nada: así tampoco pisa lo elegido con el teclado.
        if self.closing || step.0.hypot(step.1) < 3.0 { return; }
        self.last = (x, y);
        let (r, a) = (x.hypot(y), y.atan2(x));
        let n = self.nodes.len();
        let mut hot = (r >= DEAD).then(|| ((a + PI / 2.0).rem_euclid(TAU) / (TAU / n as f32)).round() as usize % n);
        let mut sub = None;
        if let (Some(h), true) = (self.hot, r >= DEAD) {
            if let Some(f) = &self.nodes[h].fan {
                let m = f.angles.len();
                let place = |a: f32| norm(a - self.nodes[h].angle) / STEP + main_sub(m) as f32;
                let inside = |off: f32, slack: f32| off > -0.5 - slack && off < m as f32 - 0.5 + slack;
                if r > OUT {
                    // Fuera del anillo manda el abanico que ya estaba abierto.
                    let off = place(a);
                    if inside(off, 0.4) {
                        hot = Some(h);
                        sub = Some(off.round().clamp(0.0, (m - 1) as f32) as usize);
                    }
                } else if heading(from, step).is_some_and(|t| inside(place(t), 0.0)) {
                    // De camino a una variante de la esquina se cruza la zona de la opción vecina.
                    hot = Some(h);
                }
            }
        }
        if let (Some(h), true) = (hot, r > OUT && hot != self.hot) {
            // Tan rápido que se llegó fuera de golpe: cuenta igual que yendo despacio.
            if let Some(f) = &self.nodes[h].fan {
                let off = (norm(a - self.nodes[h].angle) / STEP).round() + main_sub(f.angles.len()) as f32;
                sub = Some(off.clamp(0.0, (f.angles.len() - 1) as f32) as usize);
            }
        }
        if hot != self.hot { self.pinned = false; }
        (self.hot, self.sub) = (hot, sub);
    }

    /// Botón que hay justo en ese punto: la opción y, si es del abanico, la variante.
    pub fn hit(&self, x: f32, y: f32) -> Option<(usize, Option<usize>)> {
        let far = |a: f32, r: f32| (x - a.cos() * r).hypot(y - a.sin() * r);
        let near = |a: f32, r: f32| far(a, r) <= BUBBLE + 5.0;
        if let Some((h, f)) = self.hot.and_then(|h| Some((h, self.nodes[h].fan.as_ref()?))) {
            let j = (0..f.angles.len()).min_by(|a, b| far(f.angles[*a], FAN).total_cmp(&far(f.angles[*b], FAN)));
            if let Some(j) = j.filter(|j| near(f.angles[*j], FAN)) { return Some((h, Some(j))); }
        }
        // El nombre también cuenta como botón.
        self.nodes.iter().position(|n| near(n.angle, RING) || ((x - n.angle.cos() * RING).abs() < 40.0 && (BUBBLE..BUBBLE + 20.0).contains(&(y - n.angle.sin() * RING)))).map(|i| (i, None))
    }

    /// Clic con la rueda fija. `true` si hay que ejecutar ya; el primer clic en
    /// una opción con variantes solo las enseña.
    pub fn click(&mut self, x: f32, y: f32) -> bool {
        let Some((i, sub)) = self.hit(x, y) else { return false };
        let again = self.pinned && self.hot == Some(i);
        (self.hot, self.sub) = (Some(i), sub);
        if sub.is_some() || self.items[i].subs.len() == 1 || (again && !self.items[i].pick) { return true; }
        self.pinned = true;
        false
    }

    /// Teclado con la rueda fija. `true` si hay que ejecutar ya.
    pub fn key(&mut self, k: Key) -> bool {
        let n = self.items.len();
        let subs = self.hot.map_or(0, |h| self.items[h].subs.len());
        match k {
            Key::Num(j) if self.pinned => { if j < subs { self.sub = Some(j); return true; } }
            Key::Num(i) => if i < n {
                (self.hot, self.sub) = (Some(i), None);
                if self.items[i].subs.len() == 1 { return true; }
                self.key(Key::Level);
            },
            Key::Left | Key::Right => {
                let turn = |v: Option<usize>, n: usize| match v { None => 0, Some(v) => (v + if k == Key::Right { 1 } else { n - 1 }) % n };
                if self.pinned { self.sub = Some(turn(self.sub, subs)); } else { (self.hot, self.sub) = (Some(turn(self.hot, n)), None); }
            }
            Key::Level => if subs > 1 {
                self.pinned = !self.pinned;
                self.sub = self.pinned.then(|| main_sub(subs));
            },
        }
        false
    }

    /// Variante que saldría si se suelta ahora.
    pub fn target_sub(&self) -> Option<usize> {
        let it = &self.items[self.hot?];
        self.sub.or((!it.pick).then(|| main_sub(it.subs.len())))
    }
    pub fn current(&self) -> Option<Action> { Some(self.items[self.hot?].subs[self.target_sub()?]) }

    pub fn label(&self) -> String {
        match (self.hot, self.current()) {
            (_, Some(a)) => a.told(self.webp),
            (Some(_), None) => "Elige una".into(),
            _ if self.keys && !self.tell => "Haz clic en una".into(),
            _ => self.title.clone(),
        }
    }

    pub fn close(&mut self) { self.closing = true; self.show.to = 0.0; }
    pub fn gone(&self) -> bool { self.closing && self.show.v < 0.04 }

    /// Avanza la animación. `false` si ya está todo quieto y no hay que repintar.
    pub fn step(&mut self, dt: f32) -> bool {
        let mut moving = false;
        let jump = self.still;
        let mut go = |s: &mut Spring| {
            moving |= !s.still();
            if jump { (s.v, s.speed) = (s.to, 0.0); } else { s.step(dt); }
        };
        go(&mut self.show);
        for (i, n) in self.nodes.iter_mut().enumerate() {
            let on = self.hot == Some(i);
            n.hover.to = on as u8 as f32;
            go(&mut n.hover);
            go(&mut n.radius);
            if let Some(f) = &mut n.fan {
                f.show.to = on as u8 as f32;
                go(&mut f.show);
                for (j, h) in f.hover.iter_mut().enumerate() {
                    h.to = (on && self.sub == Some(j)) as u8 as f32;
                    go(h);
                }
            }
        }
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(k: Kind) -> Wheel { Wheel::new(menu(k, 1, false), "x".into()) }
    const ALL: [Kind; 6] = [Kind::Video, Kind::Audio, Kind::Image, Kind::Sound, Kind::Mixed, Kind::Link];

    #[test]
    fn straight_gesture_gives_the_usual_choice() {
        let mut v = w(Kind::Video);
        v.aim(0.0, -90.0);
        assert_eq!(v.current().unwrap().name, "Convertir a MP4");
        v.aim(0.0, -180.0);
        assert_eq!(v.current().unwrap().name, "Convertir a MP4");
        v.aim(66.0, -180.0);
        assert_eq!(v.current().unwrap().name, "Convertir a MKV");
        v.aim(0.0, 0.0);
        assert!(v.current().is_none());
    }

    fn at(a: f32, r: f32) -> (f32, f32) { (a.cos() * r, a.sin() * r) }
    /// Mueve el cursor en línea recta, con pasos de `px` píxeles.
    fn slide(v: &mut Wheel, a: (f32, f32), b: (f32, f32), px: f32) {
        let n = ((b.0 - a.0).hypot(b.1 - a.1) / px).ceil().max(1.0);
        for i in 1..=n as u32 { let t = i as f32 / n; v.aim(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t); }
    }

    #[test]
    fn real_paths_reach_every_button() {
        for (k, px) in ALL.into_iter().flat_map(|k| [1.0, 4.0, 12.0, 45.0].map(|p| (k, p))) {
            let n = w(k).items.len();
            for i in 0..n {
                let home = at(w(k).nodes[i].angle, RING);
                // Del centro a cada opción, y de ahí a cada variante por el camino más corto.
                for from in [(0.0, 0.0), (9.0, 7.0), (-11.0, 5.0)] {
                    let subs = w(k).items[i].subs.len();
                    for j in 0..subs {
                        let mut v = w(k);
                        slide(&mut v, from, home, px);
                        assert_eq!(v.hot, Some(i), "{k:?} a {}", v.items[i].name);
                        if subs == 1 { continue; }
                        let to = at(v.nodes[i].fan.as_ref().unwrap().angles[j], FAN);
                        slide(&mut v, home, to, px);
                        assert_eq!((v.hot, v.sub), (Some(i), Some(j)), "{k:?} {} variante {j}, pasos de {px}", v.items[i].name);
                    }
                }
                // De una opción a la de al lado no se queda pegado.
                for d in [1, n - 1] {
                    let mut v = w(k);
                    slide(&mut v, (0.0, 0.0), home, px);
                    let next = at(v.nodes[(i + d) % n].angle, RING);
                    slide(&mut v, home, next, px);
                    assert_eq!(v.hot, Some((i + d) % n), "{k:?} de {i} a su vecina, pasos de {px}");
                }
            }
        }
    }

    #[test]
    fn straight_out_is_always_the_default() {
        for k in ALL {
            for i in 0..w(k).items.len() {
                let mut v = w(k);
                let a = v.nodes[i].angle;
                slide(&mut v, (0.0, 0.0), at(a, 100.0), 5.0);
                let near = v.current();
                slide(&mut v, at(a, 100.0), at(a, FAN), 5.0);
                if near.is_some() { assert_eq!(v.current(), near, "{k:?} {i}"); }
            }
        }
    }

    #[test]
    fn a_flick_counts_like_a_slow_move() {
        // De un salto, sin puntos intermedios: vale mientras no se salga del sector.
        let mut v = w(Kind::Video);
        let to = at(-PI / 2.0 - STEP, FAN);
        v.aim(to.0, to.1);
        assert_eq!(v.current().unwrap().name, "Convertir a MOV");
        for k in ALL { for i in 0..w(k).items.len() { let mut v = w(k); let to = at(v.nodes[i].angle, FAN); v.aim(to.0, to.1); assert_eq!((v.hot, v.sub), (Some(i), v.nodes[i].fan.as_ref().map(|f| main_sub(f.angles.len())))); } }
    }

    #[test]
    fn what_changes_is_said_before() {
        let mut v = Wheel::new(menu(Kind::Image, 1, false), "De youtube.com".into());
        (v.keys, v.webp) = (true, true);
        assert_eq!(v.label(), "Haz clic en una");
        v.tell = true;
        assert_eq!(v.label(), "De youtube.com");
        v.key(Key::Num(5));
        assert_eq!(v.label(), "Buena calidad (WebP)");
    }

    #[test]
    fn clicks_and_keys() {
        let mut v = w(Kind::Video);
        assert!(!v.click(3.0, 3.0) && v.hot.is_none(), "el centro no es un botón");
        assert!(!v.click(0.0, -RING) && v.pinned, "el primer clic enseña las variantes");
        assert!(v.click(0.0, -RING) && v.current().unwrap().name == "Convertir a MP4");
        let cut = at(v.nodes[6].angle, RING);
        assert!(v.click(cut.0, cut.1) && v.current().unwrap().act == Act::Cut);
        let more = at(v.nodes[4].angle, RING);
        assert!(!v.click(more.0, more.1) && !v.click(more.0, more.1), "Más nunca se ejecuta sola");

        let mut v = w(Kind::Video);
        assert!(!v.key(Key::Num(3)) && v.key(Key::Num(1)) && v.current().unwrap().name == "Sacar audio en MP3");
        let mut v = w(Kind::Video);
        for _ in 0..2 { assert!(!v.key(Key::Right)); }
        assert!(!v.key(Key::Level) && !v.key(Key::Right) && v.current().unwrap().name == "Correo: 18 MB");
        assert!(!v.key(Key::Num(40)));
        v.aim(1.0, 1.0);
        assert!(v.hot.is_some(), "un temblor del ratón no borra lo elegido con el teclado");
    }

    #[test]
    fn more_needs_an_explicit_choice() {
        let mut v = w(Kind::Video);
        v.aim(0.0, 90.0);
        assert!(v.hot.is_some() && v.current().is_none());
        v.aim(0.0, 180.0);
        assert_eq!(v.current().unwrap().name, "Guardar fotograma");
    }

    #[test]
    fn every_direction_is_safe_in_every_menu() {
        for (k, easy) in ALL.into_iter().flat_map(|k| [(k, false), (k, true)]) {
            let mut v = Wheel::new(menu(k, 1, easy), "x".into());
            for i in 0..7200 {
                let (a, r) = (i as f32 * 0.0137, (i % 300) as f32);
                v.aim(a.cos() * r, a.sin() * r);
                let _ = (v.current(), v.label());
                v.step(0.016);
            }
        }
    }

    #[test]
    fn springs_survive_odd_times_and_settle() {
        for dt in [0.0, 0.001, 0.016, 0.033] {
            let mut v = w(Kind::Audio);
            for _ in 0..3000 { v.step(dt); }
            assert!(v.show.v.is_finite());
            if dt > 0.0 { assert!(!v.step(dt), "sigue moviéndose con dt {dt}"); }
        }
    }

    #[test]
    fn cutting_is_only_for_one_file() {
        let cut = |n| menu(Kind::Video, n, false).iter().any(|i| i.name == "Cortar");
        assert!(cut(1) && !cut(2));
    }

    #[test]
    fn kinds() {
        let f = |l: &[&str]| kind(&l.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(f(&["a.MP4", "b.mov"]), Some(Kind::Video));
        assert_eq!(f(&["a.mp4", "b.png"]), Some(Kind::Mixed));
        assert_eq!(f(&["a.mp4", "b.mp3", "c.mov"]), Some(Kind::Sound));
        assert_eq!(f(&["a.png", "b.mp3", "c.mov"]), Some(Kind::Mixed));
        assert_eq!(f(&["a.mp4", "b.zip"]), None);
        assert_eq!(f(&[]), None);
    }
}
