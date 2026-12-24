//! Una transcripción y su segmentación en frases, párrafos y subtítulos.
//! Todo parte de las PALABRAS con su tiempo: de ahí sale cualquier
//! granularidad sin volver a transcribir. Port de core/transcription/model.py.

use serde::{Deserialize, Serialize};

const SENTENCE_END: &[char] = &['.', '?', '!', '…', '。', '？', '！'];
const PAUSE_SENTENCE: f64 = 1.0; // s de silencio que cierran frase aunque no haya punto
const PAUSE_PARAGRAPH: f64 = 1.5; // s de silencio que abren párrafo
const MAX_SENTENCE_WORDS: usize = 40;
const PARAGRAPH_SENTENCES: usize = 5;
pub const SUB_MAX_CHARS: usize = 42; // por línea; 2 líneas por subtítulo
const SUB_MAX_SECONDS: f64 = 7.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    /// Incluye el espacio inicial si lo trae (" hola").
    pub text: String,
    #[serde(default = "one")]
    pub p: f32,
}

fn one() -> f32 {
    1.0
}

/// Un tramo con tiempos: frase, párrafo, palabra o subtítulo.
#[derive(Clone, Debug, Serialize)]
pub struct Span {
    pub start: f64,
    pub end: f64,
    pub words: Vec<Word>,
    /// Texto editado por el usuario, si lo hay.
    pub edited: Option<String>,
}

impl Span {
    fn of(words: Vec<Word>) -> Span {
        Span { start: words[0].start, end: words[words.len() - 1].end, words, edited: None }
    }
    /// Sus palabras. Si se corrigió la frase, el tiempo se reparte entre las
    /// palabras nuevas según lo largas que son.
    fn timed_words(&self) -> Vec<Word> {
        let Some(text) = &self.edited else { return self.words.clone() };
        let len = |w: &str| w.chars().count() as f64;
        let per_char = (self.end - self.start) / text.split_whitespace().map(len).sum::<f64>().max(1.0);
        let mut at = self.start;
        text.split_whitespace()
            .map(|w| {
                let start = at;
                at += len(w) * per_char;
                Word { start, end: at, text: format!(" {w}"), p: 1.0 }
            })
            .collect()
    }
    pub fn text(&self) -> String {
        match &self.edited {
            Some(t) => t.clone(),
            None => self.words.iter().map(|w| w.text.as_str()).collect::<String>().trim().to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Granularity {
    Paragraph,
    Sentence,
    Word,
    Subtitle,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transcript {
    pub words: Vec<Word>,
    pub language: String,
    /// Título visible (nombre del archivo o del vídeo).
    pub source: String,
    /// Audio local original, si lo hay (para el HTML interactivo).
    pub audio_path: Option<String>,
    pub duration: f64,
    /// Ediciones frase a frase (índice de frase → texto).
    #[serde(default)]
    pub edits: Vec<Option<String>>,
}

impl Transcript {
    pub fn sentences(&self) -> Vec<Span> {
        let mut out = Vec::new();
        let mut cur: Vec<Word> = Vec::new();
        for (i, w) in self.words.iter().enumerate() {
            cur.push(w.clone());
            let next = self.words.get(i + 1);
            let ends = w.text.trim_end().ends_with(SENTENCE_END);
            let pause = next.is_some_and(|n| n.start - w.end >= PAUSE_SENTENCE);
            if next.is_none() || ends || pause || cur.len() >= MAX_SENTENCE_WORDS {
                let mut s = Span::of(std::mem::take(&mut cur));
                s.edited = self.edits.get(out.len()).cloned().flatten();
                out.push(s);
            }
        }
        out
    }

    /// Todas las palabras, con las correcciones ya puestas.
    pub fn corrected_words(&self) -> Vec<Word> {
        self.sentences().iter().flat_map(Span::timed_words).collect()
    }

    pub fn paragraphs(&self) -> Vec<Span> {
        let sentences = self.sentences();
        let mut out = Vec::new();
        let mut group: Vec<&Span> = Vec::new();
        for (i, s) in sentences.iter().enumerate() {
            group.push(s);
            let next = sentences.get(i + 1);
            if next.is_none() || next.unwrap().start - s.end >= PAUSE_PARAGRAPH || group.len() >= PARAGRAPH_SENTENCES {
                let mut p = Span::of(group.iter().flat_map(|s| s.words.clone()).collect());
                if group.iter().any(|s| s.edited.is_some()) {
                    p.edited = Some(group.iter().map(|s| s.text()).collect::<Vec<_>>().join(" "));
                }
                out.push(p);
                group.clear();
            }
        }
        out
    }

    pub fn subtitles(&self) -> Vec<Span> {
        let mut out = Vec::new();
        for s in self.sentences() {
            let mut cur: Vec<Word> = Vec::new();
            for w in s.timed_words() {
                let candidate: String = cur.iter().chain(std::iter::once(&w)).map(|w| w.text.as_str()).collect();
                let too_long = candidate.trim().chars().count() > SUB_MAX_CHARS * 2;
                let too_slow = !cur.is_empty() && w.end - cur[0].start > SUB_MAX_SECONDS;
                if !cur.is_empty() && (too_long || too_slow) {
                    out.push(Span::of(std::mem::take(&mut cur)));
                }
                cur.push(w);
            }
            if !cur.is_empty() {
                out.push(Span::of(cur));
            }
        }
        out
    }

    pub fn spans(&self, g: Granularity) -> Vec<Span> {
        match g {
            Granularity::Paragraph => self.paragraphs(),
            Granularity::Sentence => self.sentences(),
            Granularity::Subtitle => self.subtitles(),
            Granularity::Word => self.corrected_words().into_iter().map(|w| Span::of(vec![w])).collect(),
        }
    }

    /// Cambia el texto de una frase. Dejarla como estaba quita la corrección.
    pub fn edit(&mut self, sentence: usize, text: &str) -> Result<(), String> {
        self.edits.resize(self.edits.len().max(sentence + 1), None);
        self.edits[sentence] = None;
        let original = self.sentences().get(sentence).ok_or("Esa frase no existe.")?.text();
        let text = text.trim();
        self.edits[sentence] = (text != original).then(|| text.to_string());
        Ok(())
    }
}

/// Parte un subtítulo en 2 líneas equilibradas por el espacio más centrado.
pub fn split_lines(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= SUB_MAX_CHARS {
        return text.to_string();
    }
    let middle = chars.len() / 2;
    let Some(cut) = chars.iter().enumerate().filter(|(_, c)| **c == ' ').map(|(i, _)| i).min_by_key(|i| i.abs_diff(middle)) else {
        return text.to_string();
    };
    let (a, b): (String, String) = (chars[..cut].iter().collect(), chars[cut + 1..].iter().collect());
    format!("{a}\n{b}")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn sample() -> Transcript {
        let w = |s: f64, e: f64, t: &str| Word { start: s, end: e, text: t.into(), p: 1.0 };
        Transcript {
            words: vec![
                w(0.0, 0.5, " Hola"), w(0.5, 1.0, " mundo."), w(1.1, 1.5, " Esto"), w(1.5, 2.0, " sigue"),
                w(4.0, 4.5, " Tras"), w(4.5, 5.0, " pausa."),
            ],
            language: "es".into(),
            source: "Prueba ñandú".into(),
            audio_path: None,
            duration: 5.0,
            edits: vec![],
        }
    }

    #[test]
    fn sentences_split_on_period_and_pause() {
        let t = sample();
        let s: Vec<String> = t.sentences().iter().map(|s| s.text()).collect();
        assert_eq!(s, ["Hola mundo.", "Esto sigue", "Tras pausa."]);
    }

    #[test]
    fn paragraphs_split_on_long_pause() {
        assert_eq!(sample().paragraphs().len(), 2);
    }

    #[test]
    fn edits_apply_and_flow_to_paragraphs() {
        let mut t = sample();
        t.edit(0, "Hola, mundo.").unwrap();
        assert_eq!(t.sentences()[0].text(), "Hola, mundo.");
        assert!(t.paragraphs()[0].text().starts_with("Hola, mundo."));
        t.edit(0, " Hola mundo. ").unwrap();
        assert_eq!(t.edits[0], None);
        assert!(t.edit(7, "x").is_err());
    }

    #[test]
    fn correcting_a_long_sentence_keeps_subtitles_short() {
        let mut t = sample();
        t.words = (0..38).map(|i| Word { start: i as f64 * 0.4, end: i as f64 * 0.4 + 0.4, text: " palabra".into(), p: 1.0 }).collect();
        let fixed = "corregida ".repeat(38);
        t.edit(0, &fixed).unwrap();
        let subs = t.subtitles();
        assert!(subs.len() > 3 && subs.iter().all(|s| s.text().chars().count() <= SUB_MAX_CHARS * 2 && s.end - s.start <= SUB_MAX_SECONDS + 0.01));
        assert_eq!(subs.iter().map(|s| s.text()).collect::<Vec<_>>().join(" "), fixed.trim());
        assert!((subs.last().unwrap().end - 15.2).abs() < 1e-6);
        assert!(t.spans(Granularity::Word).iter().all(|w| w.text() == "corregida"));
    }

    #[test]
    fn subtitle_lines() {
        let s = "Esta es una frase bastante larga para un subtítulo de prueba";
        let out = split_lines(s);
        assert_eq!(out.lines().count(), 2);
        assert_eq!(out.replace('\n', " "), s);
    }
}
