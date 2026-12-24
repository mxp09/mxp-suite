//! La cola: descargas, conversiones y transcripciones en un solo sitio.
//!
//! La interfaz solo pide cosas y pinta lo que llega; quién corre, cuántos a la
//! vez y qué pasa al cerrar la app se decide aquí. La cola se guarda en disco:
//! al volver a abrir, lo pendiente sigue y lo terminado continúa a la vista.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::download::{self, errors::DownloadError, Request, Session};
use crate::proc::{Cancel, CANCELLED};
use crate::{media, paths, store, transcribe};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Task {
    Download(Request),
    Media(media::Job),
    Transcribe(transcribe::Options),
}

impl Task {
    /// Cuántos de cada tipo van a la vez. Descargar espera a la red; convertir
    /// y transcribir ya usan todo el procesador con uno solo.
    fn limit(&self) -> usize {
        if matches!(self, Task::Download(_)) { 3 } else { 1 }
    }

    /// Para encadenar: "descarga esto y luego transcríbelo".
    fn set_input(&mut self, file: &std::path::Path) {
        match self {
            Task::Download(_) => {}
            Task::Media(m) => m.input = file.to_path_buf(),
            Task::Transcribe(o) => o.source = file.display().to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub title: String,
    pub task: Task,
    /// Lo que se hace con el archivo cuando este trabajo termina bien.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub then: Vec<Task>,
    pub state: State,
    #[serde(default)]
    pub percent: f64,
    /// Qué está haciendo, en palabras: "Descargando", "Preparando el audio…".
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Id en la biblioteca, si produjo una transcripción.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<DownloadError>,
}

/// Lo que manda la interfaz para añadir a la cola.
#[derive(Debug, Deserialize)]
pub struct NewJob {
    pub title: String,
    pub task: Task,
    #[serde(default)]
    pub then: Vec<Task>,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Job>,
    next: u64,
    running: HashMap<u64, Cancel>,
}

pub struct Queue {
    inner: Mutex<Inner>,
    dirty: AtomicBool,
    app: OnceLock<AppHandle>,
}

fn file() -> PathBuf {
    paths::app_data_dir().join("queue.json")
}

/// Resultado de un trabajo que ha ido bien.
#[derive(Default)]
struct Outcome {
    title: Option<String>,
    file: Option<PathBuf>,
    transcript: Option<String>,
}

fn plain(message: String) -> DownloadError {
    DownloadError { category: "error".into(), message, hint: String::new(), raw: String::new() }
}

impl Queue {
    pub fn load() -> Arc<Self> {
        let mut jobs: Vec<Job> = store::read_json(&file()).unwrap_or_default();
        for j in &mut jobs {
            if j.state == State::Running {
                (j.state, j.percent, j.message) = (State::Waiting, 0.0, String::new()); // la app se cerró a medias
            }
        }
        let next = jobs.iter().map(|j| j.id + 1).max().unwrap_or(1);
        Arc::new(Queue { inner: Mutex::new(Inner { jobs, next, ..Default::default() }), dirty: AtomicBool::new(false), app: OnceLock::new() })
    }

    /// Conecta la cola con la ventana y retoma lo pendiente.
    pub fn start(self: &Arc<Self>, app: AppHandle) {
        let _ = self.app.set(app);
        let me = self.clone();
        // Guardar como mucho una vez por segundo: con 2.000 videos en cola,
        // escribir el archivo en cada cambio pesaría más que las descargas.
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            me.save();
        });
        self.pump();
    }

    pub fn save(&self) {
        if self.dirty.swap(false, Ordering::Relaxed) {
            let jobs = self.inner.lock().unwrap().jobs.clone();
            if let Err(e) = store::write_json(&file(), &jobs) {
                tracing::warn!("No se pudo guardar la cola: {e}");
            }
        }
    }

    fn emit(&self, changed: &[Job]) {
        if let Some(app) = self.app.get() {
            let _ = app.emit("jobs", changed);
        }
    }

    /// Cambia un trabajo y avisa a la interfaz.
    fn update(&self, id: u64, f: impl FnOnce(&mut Job)) {
        let mut g = self.inner.lock().unwrap();
        if let Some(j) = g.jobs.iter_mut().find(|j| j.id == id) {
            f(j);
            let copy = j.clone();
            drop(g);
            self.emit(&[copy]);
        }
    }

    pub fn list(&self) -> Vec<Job> {
        self.inner.lock().unwrap().jobs.clone()
    }

    pub fn add(self: &Arc<Self>, new: Vec<NewJob>) -> Vec<u64> {
        let mut g = self.inner.lock().unwrap();
        let added: Vec<Job> = new
            .into_iter()
            .map(|n| {
                g.next += 1;
                Job {
                    id: g.next - 1, title: n.title, task: n.task, then: n.then, state: State::Waiting, percent: 0.0, message: String::new(),
                    speed: None, eta: None, file: None, size: None, transcript: None, error: None,
                }
            })
            .collect();
        g.jobs.extend(added.iter().cloned());
        drop(g);
        self.dirty.store(true, Ordering::Relaxed);
        self.emit(&added);
        self.pump();
        added.iter().map(|j| j.id).collect()
    }

    pub fn cancel(self: &Arc<Self>, ids: &[u64]) {
        let ids: HashSet<u64> = ids.iter().copied().collect();
        let mut g = self.inner.lock().unwrap();
        let mut changed = vec![];
        for j in g.jobs.iter_mut().filter(|j| j.state == State::Waiting && ids.contains(&j.id)) {
            j.state = State::Cancelled;
            changed.push(j.clone());
        }
        let running: Vec<Cancel> = g.running.iter().filter(|(id, _)| ids.contains(id)).map(|(_, c)| c.clone()).collect();
        drop(g);
        running.iter().for_each(Cancel::cancel); // al morir el proceso, `finish` hace el resto
        self.dirty.store(true, Ordering::Relaxed);
        self.emit(&changed);
    }

    /// Vuelve a ponerlos en espera, con la sesión que haya elegida AHORA.
    pub fn retry(self: &Arc<Self>, ids: &[u64], session: Option<Session>) {
        let ids: HashSet<u64> = ids.iter().copied().collect();
        let mut g = self.inner.lock().unwrap();
        let mut changed = vec![];
        for j in g.jobs.iter_mut().filter(|j| ids.contains(&j.id) && matches!(j.state, State::Failed | State::Cancelled)) {
            (j.state, j.percent, j.error) = (State::Waiting, 0.0, None);
            if let Some(s) = &session {
                match &mut j.task {
                    Task::Download(r) => r.session = s.clone(),
                    Task::Transcribe(o) => o.session = s.clone(),
                    Task::Media(_) => {}
                }
            }
            changed.push(j.clone());
        }
        drop(g);
        self.dirty.store(true, Ordering::Relaxed);
        self.emit(&changed);
        self.pump();
    }

    /// Quita de la lista lo que no esté en marcha. No borra archivos.
    pub fn remove(&self, ids: &[u64]) {
        let ids: HashSet<u64> = ids.iter().copied().collect();
        self.inner.lock().unwrap().jobs.retain(|j| {
            let keep = j.state == State::Running || !ids.contains(&j.id);
            if let (false, Task::Download(r)) = (keep, &j.task) {
                // Si la app se cerró a media descarga, quedó su carpeta oculta.
                let _ = std::fs::remove_dir_all(download::work_dir(&j.id.to_string(), r));
            }
            keep
        });
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Arranca todo lo que quepa según los límites de cada tipo.
    fn pump(self: &Arc<Self>) {
        let mut started = vec![];
        {
            let mut g = self.inner.lock().unwrap();
            let kind = |t: &Task| std::mem::discriminant(t);
            let mut active: HashMap<_, usize> = HashMap::new();
            for j in g.jobs.iter().filter(|j| j.state == State::Running) {
                *active.entry(kind(&j.task)).or_default() += 1;
            }
            let Inner { jobs, running, .. } = &mut *g;
            for j in jobs.iter_mut().filter(|j| j.state == State::Waiting) {
                let n = active.entry(kind(&j.task)).or_default();
                if *n < j.task.limit() {
                    *n += 1;
                    (j.state, j.message) = (State::Running, "Preparando…".into());
                    let cancel = Cancel::default();
                    running.insert(j.id, cancel.clone());
                    started.push((j.clone(), cancel));
                }
            }
        }
        self.emit(&started.iter().map(|(j, _)| j.clone()).collect::<Vec<_>>());
        for (job, cancel) in started {
            let me = self.clone();
            std::thread::spawn(move || {
                // Un fallo inesperado en un trabajo no puede dejar la cola atascada.
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.work(&job, &cancel)))
                    .unwrap_or_else(|_| Err(plain("Error interno inesperado. Vuelve a intentarlo.".into())));
                me.finish(&job, r, &cancel);
            });
        }
    }

    fn work(&self, job: &Job, cancel: &Cancel) -> Result<Outcome, DownloadError> {
        // Como mucho 5 avisos por segundo: es lo que congelaba las listas grandes.
        let mut last = (Instant::now() - Duration::from_secs(1), String::new());
        let mut report = |percent: f64, message: &str, title: Option<&str>, speed, eta| {
            if last.0.elapsed() < Duration::from_millis(200) && last.1 == message {
                return;
            }
            last = (Instant::now(), message.to_string());
            self.update(job.id, |j| {
                (j.percent, j.message, j.speed, j.eta) = (percent, message.into(), speed, eta);
                if let Some(t) = title {
                    j.title = t.into();
                }
            });
        };
        match &job.task {
            Task::Download(r) => {
                let done = download::download(&job.id.to_string(), r, cancel, &mut |p| {
                    let message = if p.processing { "Procesando" } else if p.percent > 0.0 { "Descargando" } else { "Preparando…" };
                    report(p.percent, message, p.title.as_deref(), p.speed, p.eta);
                })?;
                store::add_history(done.title.as_deref().unwrap_or(&job.title), &r.url, &r.format, &done.file);
                Ok(Outcome { title: done.title, file: Some(done.file), transcript: None })
            }
            Task::Media(m) => media::process(m, cancel, &mut |f| report(f * 100.0, "Procesando", None, None, None))
                .map(|f| Outcome { file: Some(f), ..Default::default() })
                .map_err(plain),
            Task::Transcribe(o) => {
                let t = transcribe::transcribe(o, cancel, &mut |msg, pct| report(pct, msg, None, None, None)).map_err(plain)?;
                let title = t.source.clone();
                let id = transcribe::library::save_new(&t, &o.model).map_err(plain)?;
                Ok(Outcome { title: Some(title), file: None, transcript: Some(id) })
            }
        }
    }

    fn finish(self: &Arc<Self>, job: &Job, r: Result<Outcome, DownloadError>, cancel: &Cancel) {
        self.inner.lock().unwrap().running.remove(&job.id);
        let mut chained = vec![];
        self.update(job.id, |j| {
            (j.speed, j.eta, j.message) = (None, None, String::new());
            match r {
                Ok(o) => {
                    (j.state, j.percent) = (State::Done, 100.0);
                    j.title = o.title.unwrap_or_else(|| j.title.clone());
                    j.size = o.file.as_ref().and_then(|f| f.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len());
                    (j.file, j.transcript) = (o.file, o.transcript);
                    if let Some(f) = &j.file {
                        for mut task in std::mem::take(&mut j.then) {
                            task.set_input(f);
                            chained.push(NewJob { title: j.title.clone(), task, then: vec![] });
                        }
                    }
                }
                Err(_) if cancel.is_set() => j.state = State::Cancelled,
                Err(e) if e.category == CANCELLED => j.state = State::Cancelled,
                Err(e) => {
                    tracing::error!("Trabajo {} fallido: {} · {}", j.id, e.message, crate::logs::redact(&e.raw));
                    (j.state, j.error) = (State::Failed, Some(e));
                }
            }
        });
        self.dirty.store(true, Ordering::Relaxed);
        if chained.is_empty() { self.pump() } else { drop(self.add(chained)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue() -> Arc<Queue> {
        Arc::new(Queue { inner: Mutex::new(Inner { next: 1, ..Default::default() }), dirty: AtomicBool::new(false), app: OnceLock::new() })
    }

    fn missing(kind: &str) -> NewJob {
        let task = match kind {
            "media" => serde_json::json!({"type": "media", "input": "C:\\no\\existe.mp4", "format": "mp3"}),
            _ => serde_json::json!({"type": "transcribe", "source": "C:\\no\\existe.mp3", "model": "tiny"}),
        };
        NewJob { title: kind.into(), task: serde_json::from_value(task).unwrap(), then: vec![] }
    }

    #[test]
    fn a_failure_never_blocks_the_rest() {
        let q = queue();
        let ids = q.add(vec![missing("media"), missing("transcribe"), missing("media"), missing("media")]);
        assert_eq!(ids, [1, 2, 3, 4]);
        let t = Instant::now();
        while q.list().iter().any(|j| j.state != State::Failed) {
            assert!(t.elapsed() < Duration::from_secs(20), "cola atascada: {:?}", q.list());
            std::thread::sleep(Duration::from_millis(20));
        }
        q.remove(&[1, 3]);
        assert_eq!(q.list().iter().map(|j| j.id).collect::<Vec<_>>(), [2, 4]);
    }

    #[test]
    fn jobs_survive_a_round_trip_to_disk() {
        let q = queue();
        q.inner.lock().unwrap().next = 9;
        q.add(vec![missing("media")]);
        let json = serde_json::to_string(&q.list()).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Job>>(&json).unwrap()[0].id, 9);
    }
}
