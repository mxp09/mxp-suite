// Lo común a todas las páginas: utilidades, menú, cola, historial y avisos.
// Qué se ejecuta y cuándo lo decide Rust (jobs.rs); aquí solo se pinta.
'use strict';
const MXP = (() => {
  const T = window.__TAURI__;
  const invoke = T.core.invoke;
  const $ = (s, root = document) => root.querySelector(s);
  const $$ = (s, root = document) => [...root.querySelectorAll(s)];

  /** Todo texto que venga de fuera (títulos, errores) pasa por aquí. */
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
  const name = (p) => p.split(/[\\/]/).pop();
  const icon = (n, cls = 'sm') => `<i class="i ${cls}" style="--i:url(icons/${n}.png)"></i>`;

  const fmtTime = (s) => {
    if (s == null || !isFinite(s)) return '';
    s = Math.round(s);
    const pad = (n) => String(n).padStart(2, '0');
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
    return h ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
  };
  const fmtSize = (b) => (b >= 1e9 ? `${(b / 1e9).toFixed(1).replace('.', ',')} GB` : b >= 1e6 ? `${Math.round(b / 1e6)} MB` : `${Math.max(1, Math.round(b / 1e3))} KB`);

  /** "1:23", "01:02:03" o "45" → segundos. Vacío → null. */
  function parseTime(str) {
    if (!str.trim()) return null;
    const parts = str.trim().split(':').map(Number);
    if (parts.length > 3 || parts.some((n) => !(n >= 0))) throw new Error('El corte va en minutos:segundos, por ejemplo 1:30.');
    return parts.reduce((acc, n) => acc * 60 + n, 0);
  }
  function parseRange(a, b) {
    const start = parseTime(a), end = parseTime(b);
    if (end != null && end <= (start || 0)) throw new Error('El final del corte tiene que ir después del inicio.');
    return { start, end };
  }

  function toast(msg, ms = 3500) {
    const t = $('#toast');
    t.textContent = msg;
    t.hidden = false;
    clearTimeout(toast.timer);
    toast.timer = setTimeout(() => (t.hidden = true), ms);
  }

  function ask(text, yes) {
    const d = $('#ask');
    $('p', d).textContent = text;
    $('[value=yes]', d).textContent = yes;
    d.returnValue = '';
    d.showModal();
    return new Promise((r) => {
      $$('button', d).forEach((b) => (b.onclick = () => d.close(b.value)));
      d.onclose = () => r(d.returnValue === 'yes');
    });
  }

  /** Botones de "elige uno". `options`: [valor, texto]. */
  function segmented(el, options, value, onChange) {
    el.innerHTML = options.map(([v, l]) => `<button data-v="${esc(v)}">${esc(l)}</button>`).join('');
    const set = (v) => $$('button', el).forEach((b) => { b.classList.toggle('on', b.dataset.v === String(v)); b.setAttribute('aria-pressed', b.dataset.v === String(v)); });
    el.onclick = (e) => { const b = e.target.closest('button'); if (b) { set(b.dataset.v); onChange(b.dataset.v); } };
    set(value);
    return set;
  }

  // ── Ajustes (mismas claves desde la 3.x) ──
  const settings = {};
  let saveTimer;
  function saveSettings() {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => invoke('settings_save', { settings }), 400);
  }
  const session = () => ({ browser: settings.cookies_browser || null, file: settings.cookies_file || null });

  // ── Menú ──
  let page = '';
  function showPage(p) {
    page = p;
    $$('#nav button').forEach((b) => { b.classList.toggle('active', b.dataset.page === p); b.toggleAttribute('aria-current', b.dataset.page === p); });
    $$('main > section').forEach((s) => (s.hidden = s.dataset.page !== p));
    if (p === 'history') renderHistory();
    dispatchEvent(new CustomEvent('mxp:page', { detail: p }));
  }

  // ── Cola ──
  const jobs = new Map(); // id → { job, el }
  const ENDED = ['done', 'failed', 'cancelled'];

  function jobHtml(j) {
    const pct = Math.round(j.percent);
    const btn = (act, label) => `<button class="btn" data-act="${act}">${label}</button>`;
    let status = '', acts = '', bar = '';
    if (j.state === 'waiting') { status = '<span>En espera</span>'; acts = btn('remove', 'Quitar'); }
    if (j.state === 'running') {
      status = `<span>${esc(j.message)}${pct ? ` ${pct} %` : ''}</span><span>${j.speed ? `${fmtSize(j.speed)}/s` : ''}${j.eta ? ` · ${fmtTime(j.eta)}` : ''}</span>`;
      bar = `<div class="bar"><i style="width:${pct}%"></i></div>`;
      acts = btn('cancel', 'Cancelar');
    }
    if (j.state === 'done') {
      status = `<span>Listo</span><span>${j.size ? fmtSize(j.size) : ''}</span>`;
      acts = (j.transcript ? btn('text', 'Ver texto') : btn('open', 'Abrir') + btn('reveal', 'Carpeta')) + btn('remove', 'Quitar');
    }
    if (j.state === 'cancelled') { status = '<span>Cancelado</span>'; acts = btn('retry', 'Reintentar') + btn('remove', 'Quitar'); }
    if (j.state === 'failed') {
      const e = j.error || {};
      status = `${esc(e.message)}<small>${esc(e.hint)}</small>`;
      acts = btn('retry', 'Reintentar') + (e.category === 'session' ? btn('session', 'Usar mi sesión') : '') + btn('remove', 'Quitar');
    }
    return `<div class="t cut" title="${esc(j.title)}">${esc(j.title)}</div><div class="s">${status}</div>${bar}<div class="acts">${acts}</div>`;
  }

  /** Solo se repinta lo que ha cambiado: con 2.000 en cola sigue fluido. */
  function upsert(changed) {
    const fresh = document.createDocumentFragment();
    for (const j of changed) {
      let entry = jobs.get(j.id);
      if (!entry) {
        entry = { el: document.createElement('div') };
        entry.el.dataset.id = j.id;
        fresh.append(entry.el);
        jobs.set(j.id, entry);
      }
      const { el, job: old } = entry;
      entry.job = j;
      if (old?.state === 'running' && j.state === 'running') {
        // Mientras avanza no se tocan los botones: se podría perder el clic.
        const tmp = document.createElement('div');
        tmp.innerHTML = jobHtml(j);
        for (let i = 0; i < 3; i++) if (el.children[i].outerHTML !== tmp.children[0].outerHTML) el.children[i].replaceWith(tmp.children[0]); else tmp.children[0].remove();
      } else {
        el.className = `job ${j.state}`;
        el.innerHTML = jobHtml(j);
      }
      if (old && old.state !== j.state && ENDED.includes(j.state)) ended(j);
    }
    $('#queue').append(fresh);
    renderTotal();
  }

  let finished = { done: 0, failed: 0 };
  function ended(j) {
    if (j.state in finished) finished[j.state]++;
    if (j.transcript) dispatchEvent(new CustomEvent('mxp:transcript', { detail: j }));
    if ([...jobs.values()].some(({ job }) => !ENDED.includes(job.state))) return;
    const { done, failed } = finished;
    finished = { done: 0, failed: 0 };
    if (done + failed) notify(failed ? `${done} listos, ${failed} con error` : done === 1 ? 'Listo' : `${done} trabajos listos`, j.title);
  }

  function renderTotal() {
    const all = [...jobs.values()].map((e) => e.job);
    const live = all.filter((j) => j.state !== 'cancelled');
    const active = live.filter((j) => !ENDED.includes(j.state));
    $('#queue-empty').hidden = all.length > 0;
    $('#queue-clear').hidden = !all.some((j) => ENDED.includes(j.state));
    $('#total').hidden = !active.length;
    if (!active.length) return;
    const pct = Math.floor(live.reduce((s, j) => s + (ENDED.includes(j.state) ? 100 : j.percent), 0) / live.length);
    $('#ring').style.setProperty('--p', pct);
    $('#ring b').textContent = `${pct} %`;
    $('#total-title').textContent = `${live.length - active.length} de ${live.length} terminados`;
    const speed = active.reduce((s, j) => s + (j.speed || 0), 0);
    $('#total-detail').textContent = speed ? `Bajando a ${fmtSize(speed)}/s` : 'En marcha';
  }

  function removeJobs(ids) {
    invoke('queue_remove', { ids });
    for (const id of ids) { jobs.get(id).el.remove(); jobs.delete(id); }
    renderTotal();
  }

  $('#queue').onclick = (e) => {
    const act = e.target.closest('[data-act]')?.dataset.act;
    if (!act) return;
    const { job } = jobs.get(Number(e.target.closest('.job').dataset.id));
    const ids = [job.id];
    ({
      cancel: () => invoke('queue_cancel', { ids }),
      retry: () => invoke('queue_retry', { ids, session: session() }),
      remove: () => removeJobs(ids),
      open: () => openFile(job.file),
      reveal: () => reveal(job.file),
      text: () => dispatchEvent(new CustomEvent('mxp:open-transcript', { detail: job.transcript })),
      session: () => { showPage('download'); $('#more').open = true; $('#cookies-browser').focus(); },
    })[act]();
  };
  $('#queue-clear').onclick = () => removeJobs([...jobs.values()].filter(({ job }) => ENDED.includes(job.state)).map(({ job }) => job.id));

  /** Añade trabajos: [{ title, task, then }]. */
  const enqueue = (list) => invoke('queue_add', { jobs: list }).catch((e) => toast(`No se pudo añadir a la cola: ${e}`, 8000));
  const openFile = (path) => invoke('open_file', { path }).catch((e) => toast(String(e)));
  const reveal = (path) => T.opener.revealItemInDir(path).catch(() => toast('El archivo ya no está en su sitio.'));

  // ── Historial ──
  let history = [];
  async function renderHistory() {
    history = await invoke('history_list');
    drawHistory();
  }
  function drawHistory() {
    const q = $('#history-search').value.toLowerCase();
    const shown = history.map((h, i) => [h, i]).filter(([h]) => h.title.toLowerCase().includes(q));
    $('#history-list').innerHTML = shown.map(([h, i]) => `<div class="item"><span class="orb">${esc(h.format.toUpperCase().slice(0, 4))}</span>
      <div class="grow"><div class="cut">${esc(h.title)}</div><small>${esc(h.date)}</small></div>
      ${h.file ? `<button class="btn" data-open="${i}">Abrir</button>` : ''}<button class="btn" data-again="${i}">Usar enlace</button></div>`).join('')
      || `<div class="empty"><b>${q ? 'Sin resultados' : 'Aún no hay descargas'}</b>${q ? 'Prueba con otra palabra del título.' : 'Pega un enlace en Descargar para empezar.'}</div>`;
  }
  $('#history-search').oninput = drawHistory;
  $('#history-list').onclick = (e) => {
    const { open, again } = e.target.dataset;
    if (open) openFile(history[open].file);
    if (again) { showPage('download'); dispatchEvent(new CustomEvent('mxp:url', { detail: history[again].url })); }
  };
  $('#history-clear').onclick = async () => {
    if (await ask('¿Borrar todo el historial?\nLos archivos descargados no se tocan.', 'Borrar historial')) { await invoke('history_clear'); renderHistory(); }
  };

  // ── Avisos ──
  /** Aviso de Windows solo si la ventana no está delante. */
  async function notify(title, body) {
    if (document.hasFocus()) return;
    try {
      const n = T.notification;
      if ((await n.isPermissionGranted()) || (await n.requestPermission()) === 'granted') n.sendNotification({ title, body });
    } catch { /* sin notificaciones no pasa nada */ }
  }

  async function checkTools() {
    const broken = (await invoke('tools_status')).filter((t) => !t.ok && t.tool !== 'asr-gpu');
    $('#tools-banner').hidden = !broken.length;
    $('#tools-banner').innerHTML = `<b>Faltan componentes:</b> ${broken.map((t) => `${esc(t.label)} (${esc(t.problem)})`).join('; ')}. Vuelve a ejecutar el instalador de MXP Suite para repararlo.`;
  }

  async function checkUpdate() {
    const u = await invoke('update_check').catch(() => null);
    if (!u) return;
    $('#update-slot').innerHTML = `<div class="update"><b class="wide">Versión ${esc(u.version)} disponible</b><button class="btn primary" title="Actualizar">${icon('download')}<span class="wide">Actualizar</span></button></div>`;
    const b = $('#update-slot button');
    T.event.listen('update', ({ payload: [done, total] }) => { b.lastChild.textContent = `${Math.round((done / total) * 100)} %`; });
    b.onclick = async () => {
      b.disabled = true;
      try { await invoke('update_install'); } catch (e) { toast(String(e), 8000); b.disabled = false; b.lastChild.textContent = 'Actualizar'; }
    };
  }

  async function start() {
    $$('#nav button').forEach((b) => (b.onclick = () => showPage(b.dataset.page)));
    addEventListener('keydown', (e) => {
      if (!e.ctrlKey || e.altKey || e.shiftKey) return;
      const p = $$('#nav button')[Number(e.key) - 1];
      if (p) { e.preventDefault(); showPage(p.dataset.page); }
    });
    T.webview.getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      if (p.type === 'enter') $('#dropzone').hidden = !p.paths?.length;
      if (p.type === 'leave' || p.type === 'drop') $('#dropzone').hidden = true;
      if (p.type !== 'drop' || !p.paths?.length) return;
      if (page === 'download' || page === 'history') showPage('convert');
      dispatchEvent(new CustomEvent('mxp:drop', { detail: { page, paths: p.paths } }));
    });

    const [info, saved] = await Promise.all([invoke('app_info'), invoke('settings_load')]);
    Object.assign(settings, saved);
    settings.output_dir ||= info.download_dir;
    if (settings.cookies_browser === 'ninguno') settings.cookies_browser = ''; // así lo guardaba la 4.0
    $('#version').textContent = `Versión ${info.version}`;
    // Escuchar antes de pedir la lista: así no se escapa ningún cambio.
    await T.event.listen('jobs', ({ payload }) => upsert(payload));
    const list = await invoke('queue_list');
    upsert(list.filter((j) => !jobs.has(j.id)));
    dispatchEvent(new CustomEvent('mxp:ready'));
    showPage('download');
    checkTools();
    checkUpdate();
  }

  return { T, invoke, $, $$, esc, name, icon, fmtTime, fmtSize, parseRange, toast, ask, segmented, settings, saveSettings, session, showPage, enqueue, reveal, start, jobs, upsert, get page() { return page; } };
})();
