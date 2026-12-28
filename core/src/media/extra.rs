//! Arreglos rápidos de un toque: mudo, fotograma, girar, tamaño, quitar datos
//! personales y unir imágenes en un PDF. Nunca tocan el original.

use std::path::{Path, PathBuf};

use super::{fits, gpu, media_type, probe, v, Job, MediaType, Run, EVEN, WHITE};
use crate::download::unique;
use crate::proc::{Cancel, TempDir, CANCELLED};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    Mute,
    Frame,
    Rotate,
    /// A la mitad de ancho y alto.
    Half,
    /// Lado largo máximo, sin agrandar nunca.
    Long(u32),
    /// Fuera ubicación, cámara, fechas y miniaturas; los píxeles no se tocan.
    Clean,
}

fn job(input: &Path) -> Job {
    serde_json::from_value(serde_json::json!({ "input": input })).expect("trabajo mínimo")
}
fn ext(p: &Path) -> String {
    p.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

pub fn extra(input: &Path, what: Extra, cancel: &Cancel, on: &mut dyn FnMut(f64)) -> Result<PathBuf, String> {
    if !input.is_file() {
        return Err("El archivo ya no está en su sitio.".into());
    }
    let j = job(input);
    let mut r = Run { job: &j, seconds: 0.0, cancel, on, cwd: None };
    match (media_type(input), what) {
        (Some(MediaType::Video), Extra::Mute | Extra::Frame | Extra::Rotate) => {
            let p = probe(input)?;
            if p.video.is_empty() {
                return Err("Este archivo no tiene imagen.".into());
            }
            r.seconds = p.duration;
            match what {
                Extra::Mute => {
                    let out = r.out("_sin_sonido", &ext(input));
                    r.ffmpeg(&[r.input(), v(&["-map", "0:v:0", "-c", "copy", "-an"])].concat(), &out).map(|_| out)
                }
                // El del medio: el primero suele ser negro.
                Extra::Frame => {
                    let out = r.out("_fotograma", "png");
                    let at = |t: f64| [v(&["-ss", &t.to_string()]), v(&["-i", &input.display().to_string(), "-map", "0:v:0", "-frames:v", "1"])].concat();
                    // Si el sonido dura más que la imagen, a la mitad puede no haber nada.
                    match r.ffmpeg(&at(p.duration / 2.0), &out) {
                        Err(e) if e != CANCELLED => r.ffmpeg(&at(0.0), &out),
                        other => other,
                    }.map(|_| out)
                }
                _ => rotate(&mut r, &p),
            }
        }
        (Some(MediaType::Image), Extra::Clean) => clean(&mut r),
        (Some(MediaType::Image), Extra::Rotate) => picture(&mut r, "transpose=1", "_girado"),
        (Some(MediaType::Image), Extra::Half) => picture(&mut r, "scale=w='max(1,trunc(iw/2))':h='max(1,trunc(ih/2))':flags=lanczos", "_50"),
        (Some(MediaType::Image), Extra::Long(n)) => {
            picture(&mut r, &format!("scale=w='if(gte(iw,ih),min({n},iw),-1)':h='if(gte(iw,ih),-1,min({n},ih))':flags=lanczos"), &format!("_{n}"))
        }
        _ => Err("Eso no se puede hacer con este archivo.".into()),
    }
}

fn rotate(r: &mut Run, p: &super::Probe) -> Result<PathBuf, String> {
    let src = ext(&r.job.input);
    let container = if matches!(src.as_str(), "mp4" | "mov" | "mkv" | "m4v") { src.as_str() } else { "mp4" };
    let sound = if p.sounds.iter().all(|a| fits(container, "h264", "", a).1) { v(&["-c:a", "copy"]) } else { v(&["-c:a", "aac", "-b:a", "160k"]) };
    let out = r.out("_girado", container);
    let mut last = String::new();
    for enc in gpu::best_encoder("h264").into_iter().chain([gpu::cpu_encoder("h264")]) {
        let args = [
            r.input(), v(&["-map", "0:v:0", "-map", "0:a?", "-c:v", enc]), gpu::encoder_args(enc, 20),
            v(&["-pix_fmt", "yuv420p", "-vf", &format!("transpose=1,{EVEN}")]), sound.clone(),
            if container == "mkv" { vec![] } else { v(&["-movflags", "+faststart"]) },
        ].concat();
        match r.ffmpeg(&args, &out) {
            Ok(()) => return Ok(out),
            Err(e) if e == CANCELLED => return Err(e),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Guarda la imagen con ese filtro, en su mismo formato (HEIC sale en JPG).
fn picture(r: &mut Run, filter: &str, suffix: &str) -> Result<PathBuf, String> {
    let src = ext(&r.job.input);
    let fmt = if matches!(src.as_str(), "heic" | "heif" | "jpeg") { "jpg" } else { src.as_str() };
    let quality = match fmt {
        "jpg" => v(&["-q:v", "2"]),
        "webp" => v(&["-c:v", "libwebp", "-quality", "92"]),
        "avif" => v(&["-c:v", "libaom-av1", "-still-picture", "1", "-crf", "20"]),
        _ => vec![],
    };
    // Un GIF animado sigue animado, con su propia paleta.
    let (filter, one) = if fmt == "gif" { (format!("{filter},split[a][b];[a]palettegen[p];[b][p]paletteuse"), vec![]) } else { (filter.to_string(), v(&["-frames:v", "1"])) };
    let out = r.out(suffix, fmt);
    r.ffmpeg(&[r.input(), v(&["-map_metadata", "-1", "-vf", &filter]), one, quality].concat(), &out).map(|_| out)
}

/// Quita los datos sin recomprimir. Si el formato no lo permite, se vuelve a
/// guardar y se limpia el resultado igualmente.
fn clean(r: &mut Run) -> Result<PathBuf, String> {
    const SUFFIX: &str = "_sin_ubicacion";
    let input = &r.job.input;
    let data = std::fs::read(input).map_err(|e| e.to_string())?;
    if let Some(bytes) = strip(&data) {
        let out = r.out(SUFFIX, &ext(input));
        return std::fs::write(&out, bytes).map(|_| out).map_err(|e| e.to_string());
    }
    let out = picture(r, "null", SUFFIX)?;
    let again = std::fs::read(&out).map_err(|e| e.to_string())?;
    if let Some(bytes) = strip(&again) {
        std::fs::write(&out, bytes).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// JPG, PNG o WebP sin datos personales. `None` si no es ninguno o está roto.
fn strip(d: &[u8]) -> Option<Vec<u8>> {
    if d.starts_with(&[0xff, 0xd8]) {
        strip_jpeg(d)
    } else if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        strip_png(d)
    } else if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"WEBP") {
        strip_webp(d)
    } else {
        None
    }
}

fn strip_jpeg(d: &[u8]) -> Option<Vec<u8>> {
    let (mut i, mut body, mut turn) = (2, vec![], None);
    loop {
        while *d.get(i)? == 0xff && *d.get(i + 1)? == 0xff { i += 1; }
        if d[i] != 0xff { return None; }
        let m = *d.get(i + 1)?;
        if m == 0xd9 {
            // Se corta aquí: detrás puede venir otra foto completa con sus datos.
            body.extend([0xff, 0xd9]);
            break;
        }
        let len = u16::from_be_bytes([*d.get(i + 2)?, *d.get(i + 3)?]) as usize;
        if len < 2 { return None; }
        let seg = d.get(i..i + 2 + len)?;
        if m == 0xe1 && turn.is_none() { turn = orientation(&seg[4..]); }
        // Se quedan el color (APP0, ICC, Adobe) y la imagen; el resto fuera.
        let keep = match m { 0xe0 | 0xee => true, 0xe2 => seg[4..].starts_with(b"ICC_PROFILE\0"), 0xe1..=0xef | 0xfe => false, _ => true };
        if keep { body.extend(seg); }
        i += seg.len();
        if m == 0xda {
            let from = i;
            while !(*d.get(i)? == 0xff && !matches!(*d.get(i + 1)?, 0 | 0xd0..=0xd7 | 0xff)) { i += 1; }
            body.extend(&d[from..i]);
        }
    }
    let mut out = vec![0xff, 0xd8];
    if let Some(t @ 2..=8) = turn {
        // Sin esto, las fotos verticales del móvil saldrían tumbadas.
        out.extend(b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
        out.extend([t, 0, 0, 0, 0, 0, 0]);
    }
    out.extend(body);
    Some(out)
}

/// Giro (1 a 8) apuntado en los datos EXIF.
fn orientation(app1: &[u8]) -> Option<u8> {
    let t = app1.strip_prefix(b"Exif\0\0")?;
    let little = t.starts_with(b"II");
    let u16_at = |i: usize| t.get(i..i + 2).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let ifd = t.get(4..8).map(|b| if little { u32::from_le_bytes(b.try_into().unwrap()) } else { u32::from_be_bytes(b.try_into().unwrap()) })? as usize;
    (0..u16_at(ifd)? as usize).map(|k| ifd + 2 + k * 12).find(|&e| u16_at(e) == Some(0x112)).and_then(|e| u16_at(e + 8)).map(|v| v as u8)
}

fn strip_png(d: &[u8]) -> Option<Vec<u8>> {
    let (mut i, mut out) = (8, d[..8].to_vec());
    loop {
        let len = u32::from_be_bytes(d.get(i..i + 4)?.try_into().ok()?) as usize;
        let chunk = d.get(i..i.checked_add(len)?.checked_add(12)?)?;
        let kind = &chunk[4..8];
        if ![&b"eXIf"[..], b"tEXt", b"zTXt", b"iTXt", b"tIME"].contains(&kind) { out.extend(chunk); }
        if kind == b"IEND" { return Some(out); }
        i += chunk.len();
    }
}

fn strip_webp(d: &[u8]) -> Option<Vec<u8>> {
    let end = (u32::from_le_bytes(d.get(4..8)?.try_into().ok()?) as usize).checked_add(8)?.min(d.len());
    let (mut i, mut out) = (12, d[..12].to_vec());
    while i + 8 <= end {
        let len = u32::from_le_bytes(d[i + 4..i + 8].try_into().ok()?) as usize;
        let total = len.checked_add(8 + (len & 1))?;
        let chunk = d.get(i..(i.checked_add(total)?).min(d.len()))?;
        if !matches!(&chunk[..4], b"EXIF" | b"XMP ") {
            let at = out.len();
            out.extend(chunk);
            if chunk.starts_with(b"VP8X") { *out.get_mut(at + 8)? &= !0x0c; }
        }
        i += total;
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Some(out)
}

/// Una página por imagen, cada una con la forma de su imagen.
pub fn pdf(files: &[PathBuf], cancel: &Cancel, on: &mut dyn FnMut(f64)) -> Result<PathBuf, String> {
    let first = files.first().ok_or("No hay imágenes.")?;
    let tmp = TempDir::new("pdf")?;
    let mut pages = vec![];
    for (i, f) in files.iter().enumerate() {
        let j = job(f);
        let mut r = Run { job: &j, seconds: 0.0, cancel, on: &mut |_| {}, cwd: None };
        let jpg = tmp.0.join(format!("{i}.jpg"));
        r.ffmpeg(&[r.input(), v(&["-map_metadata", "-1", "-vf", WHITE, "-frames:v", "1", "-pix_fmt", "yuvj444p", "-q:v", "2"])].concat(), &jpg)
            .map_err(|e| if e == CANCELLED { e } else { format!("{}: {e}", f.file_name().unwrap_or_default().to_string_lossy()) })?;
        let bytes = std::fs::read(&jpg).map_err(|e| e.to_string())?;
        let (w, h) = jpeg_size(&bytes).ok_or("No se pudo leer una de las imágenes.")?;
        pages.push((w, h, jpg));
        on((i + 1) as f64 / files.len() as f64);
    }
    let out = unique(&first.with_extension("pdf"));
    if let Err(e) = write_pdf(&out, &pages) {
        let _ = std::fs::remove_file(&out);
        return Err(e.to_string());
    }
    Ok(out)
}

fn jpeg_size(d: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    loop {
        let (m, len) = (*d.get(i + 1)?, u16::from_be_bytes([*d.get(i + 2)?, *d.get(i + 3)?]) as usize);
        if matches!(m, 0xc0..=0xc2) {
            let n = |k: usize| Some(u16::from_be_bytes([*d.get(i + k)?, *d.get(i + k + 1)?]) as u32);
            return Some((n(7)?, n(5)?));
        }
        i += 2 + len;
    }
}

/// De página en página: con cien fotos no hay que tenerlas todas en memoria.
fn write_pdf(out: &Path, pages: &[(u32, u32, PathBuf)]) -> std::io::Result<()> {
    use std::io::Write;
    struct Pdf { w: std::io::BufWriter<std::fs::File>, len: usize, at: Vec<usize> }
    impl Pdf {
        fn put(&mut self, b: &[u8]) -> std::io::Result<()> {
            self.len += b.len();
            self.w.write_all(b)
        }
        fn obj(&mut self, head: &str, data: Option<&[u8]>) -> std::io::Result<()> {
            self.at.push(self.len);
            self.put(format!("{} 0 obj\n{head}\n", self.at.len()).as_bytes())?;
            if let Some(d) = data {
                self.put(b"stream\n")?;
                self.put(d)?;
                self.put(b"\nendstream\n")?;
            }
            self.put(b"endobj\n")
        }
    }
    let mut o = Pdf { w: std::io::BufWriter::new(std::fs::File::create(out)?), len: 0, at: vec![] };
    o.put(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")?;
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + i * 3)).collect();
    o.obj("<< /Type /Catalog /Pages 2 0 R >>", None)?;
    o.obj(&format!("<< /Type /Pages /Count {} /Kids [ {kids}] >>", pages.len()), None)?;
    for (i, (w, h, file)) in pages.iter().enumerate() {
        let jpg = std::fs::read(file)?;
        // Lado largo de un A4 si es horizontal; ancho de un A4 si es vertical.
        let pw = if w > h { 841.89 } else { 595.28 };
        let ph = pw * *h as f64 / *w as f64;
        let n = 3 + i * 3;
        let draw = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /I Do Q");
        o.obj(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /I {} 0 R >> >> /Contents {} 0 R >>", n + 1, n + 2), None)?;
        o.obj(&format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>", jpg.len()), Some(&jpg))?;
        o.obj(&format!("<< /Length {} >>", draw.len()), Some(draw.as_bytes()))?;
    }
    let (start, n) = (o.len, o.at.len() + 1);
    o.put(format!("xref\n0 {n}\n0000000000 65535 f \n").as_bytes())?;
    for a in o.at.clone() { o.put(format!("{a:010} 00000 n \n").as_bytes())?; }
    o.put(format!("trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes())?;
    o.w.flush()
}

/// Tira para elegir un corte: fotogramas repartidos, o la onda si es sonido.
/// Devuelve píxeles BGRA de `w`×`h`.
pub fn strip_preview(input: &Path, w: u32, h: u32, cancel: &Cancel) -> Result<Vec<u8>, String> {
    const N: u32 = 8;
    let p = probe(input)?;
    let tmp = TempDir::new("tira")?;
    let raw = tmp.0.join("tira.raw");
    let j = job(input);
    let mut r = Run { job: &j, seconds: 0.0, cancel, on: &mut |_| {}, cwd: None };
    let mut args = vec![];
    if p.video.is_empty() {
        args.extend(r.input());
        args.extend(v(&["-filter_complex", &format!("[0:a:0]aformat=channel_layouts=mono,showwavespic=s={w}x{h}:colors=0xffd633")]));
    } else {
        let mut filter = String::new();
        for k in 0..N {
            args.extend(v(&["-ss", &(p.duration * (k as f64 + 0.5) / N as f64).to_string()]));
            args.extend(r.input());
            let tile = w * (k + 1) / N - w * k / N;
            filter += &format!("[{k}:v:0]scale={tile}:{h}:force_original_aspect_ratio=increase,crop={tile}:{h},setsar=1,format=bgra,setpts=0[t{k}];");
        }
        filter += &(0..N).map(|k| format!("[t{k}]")).collect::<String>();
        args.extend(v(&["-filter_complex", &format!("{filter}hstack=inputs={N}")]));
    }
    args.extend(v(&["-frames:v", "1", "-pix_fmt", "bgra", "-f", "rawvideo"]));
    r.ffmpeg(&args, &raw)?;
    let px = std::fs::read(&raw).map_err(|e| e.to_string())?;
    if px.len() == (w * h * 4) as usize { Ok(px) } else { Err("tira incompleta".into()) }
}

/// Duración en segundos y si tiene imagen.
pub fn duration(input: &Path) -> Result<(f64, bool), String> {
    probe(input).map(|p| (p.duration, !p.video.is_empty()))
}

/// El fotograma de ese segundo, centrado en `w`×`h` (BGRA).
pub fn still(input: &Path, t: f64, w: u32, h: u32, cancel: &Cancel) -> Result<Vec<u8>, String> {
    let tmp = TempDir::new("vista")?;
    let raw = tmp.0.join("vista.raw");
    let j = job(input);
    let mut r = Run { job: &j, seconds: 0.0, cancel, on: &mut |_| {}, cwd: None };
    let filter = format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:-1:-1:black,format=bgra");
    let args = [v(&["-ss", &t.max(0.0).to_string()]), r.input(), v(&["-map", "0:v:0", "-frames:v", "1", "-vf", &filter, "-f", "rawvideo"])].concat();
    r.ffmpeg(&args, &raw)?;
    let px = std::fs::read(&raw).map_err(|e| e.to_string())?;
    if px.len() == (w * h * 4) as usize { Ok(px) } else { Err("fotograma incompleto".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPS: &[u8] = b"SECRETO-GPS";

    /// JPG con giro 6 y "ubicación" en EXIF, otra foto pegada detrás y su color.
    fn photo() -> Vec<u8> {
        let mut d = vec![0xff, 0xd8];
        let mut seg = |m: u8, b: &[u8]| { d.extend([0xff, m]); d.extend(((b.len() + 2) as u16).to_be_bytes()); d.extend(b); };
        seg(0xe0, b"JFIF\0");
        seg(0xe1, &[b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0", GPS].concat());
        seg(0xe1, &[b"http://ns.adobe.com/xap/1.0/\0", GPS].concat());
        seg(0xe2, b"ICC_PROFILE\0color");
        seg(0xe2, &[b"MPF\0", GPS].concat());
        seg(0xfe, GPS);
        seg(0xda, b"cabecera");
        d.extend([1, 2, 0xff, 0, 3, 0xff, 0xd0, 4, 0xff, 0xd9]);
        d.extend(GPS);
        d
    }
    fn has(d: &[u8], what: &[u8]) -> bool { d.windows(what.len()).any(|w| w == what) }

    #[test]
    fn location_is_gone_but_the_photo_stays_upright() {
        let out = strip(&photo()).unwrap();
        assert!(!has(&out, GPS) && has(&out, b"ICC_PROFILE\0color") && has(&out, &[1, 2, 0xff, 0, 3, 0xff, 0xd0, 4, 0xff, 0xd9]));
        assert_eq!(orientation(&out[6..]), Some(6));
        assert_eq!(strip(&out).unwrap(), out); // limpiar dos veces no cambia nada
    }

    #[test]
    fn broken_files_never_panic() {
        let p = photo();
        for n in 0..p.len() { let _ = strip(&p[..n]); }
        assert!(strip(b"\xff\xd8\xff\xe1\0\0\xff\xd9").is_none() && strip(b"\xff\xd8\xff\xe1\0\x01\xff\xd9").is_none());
        for n in 0..40 { let _ = strip(&[b"\x89PNG\r\n\x1a\n".to_vec(), vec![0xff; n]].concat()); let _ = strip(&[b"RIFF\xff\xff\xff\xffWEBP".to_vec(), vec![0xff; n]].concat()); }
    }
}

#[cfg(test)]
mod ffmpeg_tests {
    //! Necesitan vendor/bin: `MXP_TOOLS_DIR=… cargo test -- --ignored`.
    use super::*;
    use crate::tools::{self, Tool};
    use std::process::Command;

    fn make(dir: &Path, name: &str, args: &str) -> PathBuf {
        let out = dir.join(name);
        assert!(Command::new(tools::path(Tool::Ffmpeg).unwrap()).args(["-y", "-loglevel", "error"]).args(args.split(' ')).arg(&out).status().unwrap().success());
        out
    }
    fn size(f: &Path) -> String {
        let o = Command::new(tools::path(Tool::Ffprobe).unwrap()).args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=width,height", "-of", "csv=p=0:s=x"]).arg(f).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().trim_end_matches('x').into()
    }

    #[test]
    #[ignore]
    fn quick_fixes() {
        let tmp = TempDir::new("extra ñ 100%").unwrap();
        let d = &tmp.0;
        let go = |f: &Path, e| extra(f, e, &Cancel::default(), &mut |_| {}).unwrap_or_else(|x| panic!("{f:?} {e:?}: {x}"));
        let clip = make(d, "clip.mp4", "-f lavfi -i testsrc=s=320x180:d=4 -f lavfi -i sine=d=4 -shortest -c:v libx264 -c:a aac");
        let mute = go(&clip, Extra::Mute);
        assert!(probe(&mute).unwrap().audio.is_empty() && mute.ends_with("clip_sin_sonido.mp4"));
        assert_eq!(size(&go(&clip, Extra::Frame)), "320x180");
        let turned = go(&clip, Extra::Rotate);
        assert_eq!(size(&turned), "180x320");
        assert_eq!(probe(&turned).unwrap().audio, "aac");
        let vp9 = make(d, "web.webm", "-f lavfi -i testsrc=s=320x180:d=1 -f lavfi -i sine=d=1 -c:v libvpx-vp9 -c:a libopus");
        assert_eq!(size(&go(&vp9, Extra::Rotate)), "180x320");

        for name in ["a.png", "a.jpg", "a.webp", "a.avif", "a.tiff", "a.bmp", "a.gif"] {
            let one = if name == "a.gif" { "-f lavfi -i testsrc=s=300x200:d=1:r=5" } else { "-f lavfi -i testsrc=s=300x200 -frames:v 1" };
            let f = make(d, name, one);
            assert_eq!(size(&go(&f, Extra::Half)), "150x100", "{name}");
            assert_eq!(size(&go(&f, Extra::Rotate)), "200x300", "{name}");
            assert_eq!(size(&go(&f, Extra::Long(120))), "120x80", "{name}");
            assert_eq!(size(&go(&f, Extra::Long(5000))), "300x200", "{name}");
            assert_eq!(size(&go(&f, Extra::Clean)), "300x200", "{name}");
        }
        // Foto de móvil: apaisada en el archivo, vertical por EXIF.
        let plain = std::fs::read(d.join("a.jpg")).unwrap();
        let phone = d.join("movil.jpg");
        std::fs::write(&phone, [&plain[..2], b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0", &plain[2..]].concat()).unwrap();
        assert_eq!(size(&go(&phone, Extra::Half)), "100x150", "se perdió la orientación");
        assert_eq!(size(&go(&phone, Extra::Rotate)), "300x200", "gira desde como se ve");

        let clear = make(d, "clara.png", "-f lavfi -i color=black@0:s=64x64,format=rgba -frames:v 1");
        let doc = pdf(&[d.join("a.png"), clear, phone], &Cancel::default(), &mut |_| {}).unwrap();
        assert!(doc.ends_with("a.pdf"));
        std::fs::copy(&doc, std::env::temp_dir().join("mxp-prueba.pdf")).unwrap();

        // Nombres con % (típicos de una descarga): FFmpeg los usa como plantilla.
        let odd = d.join("mi%20foto%03d 100%d.jpg");
        std::fs::copy(d.join("a.jpg"), &odd).unwrap();
        for e in [Extra::Half, Extra::Rotate, Extra::Clean] { assert_eq!(go(&odd, e).parent(), odd.parent()); }
        let j = serde_json::from_value(serde_json::json!({"input": odd, "format": "png"})).unwrap();
        assert!(super::super::process(&j, &Cancel::default(), &mut |_| {}).unwrap().ends_with("mi%20foto%03d 100%d.png"));

        // Sonido más largo que la imagen: a la mitad ya no hay fotograma.
        let short = make(d, "corta.mkv", "-f lavfi -i testsrc=s=64x64:d=1 -f lavfi -i sine=d=20 -c:v libx264 -c:a aac");
        assert!(extra(&short, Extra::Frame, &Cancel::default(), &mut |_| {}).is_ok_and(|f| size(&f) == "64x64"));

        assert_eq!(strip_preview(&clip, 413, 57, &Cancel::default()).unwrap().len(), 413 * 57 * 4);
        assert_eq!(still(&clip, 2.5, 321, 181, &Cancel::default()).unwrap().len(), 321 * 181 * 4);
        assert!(duration(&clip).unwrap().1);
        let wav = make(d, "voz.wav", "-f lavfi -i sine=d=3");
        assert!(strip_preview(&wav, 413, 57, &Cancel::default()).unwrap().iter().any(|b| *b > 0));
        assert!(extra(&wav, Extra::Mute, &Cancel::default(), &mut |_| {}).is_err());
    }
}
