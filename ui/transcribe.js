// Página Transcribir: archivos, modelos, biblioteca, editor y exportación.
'use strict';
(() => {
  const { T, invoke, esc, icon, name, fmtTime, fmtSize, toast, ask, settings } = MXP;
  const root = document.getElementById('transcribe-root');
  const $ = (s) => root.querySelector(s);

  const FORMATS = [['txt', 'Texto (TXT)'], ['docx', 'Word (DOCX)'], ['pdf', 'PDF'], ['srt', 'Subtítulos SRT'], ['vtt', 'Subtítulos VTT'], ['md', 'Markdown'],
    ['html', 'Página web (HTML)'], ['csv', 'Excel (CSV)'], ['tsv', 'TSV'], ['json', 'JSON'], ['lrc', 'Letra de canción (LRC)']];
  const MEDIA = ['mp3', 'wav', 'm4a', 'aac', 'flac', 'ogg', 'opus', 'wma', 'aiff', 'mp4', 'mkv', 'mov', 'webm', 'avi', 'wmv', 'm4v', 'mpg', 'mpeg', '3gp', 'ts', 'mts', 'flv'];
  const VIDEO = MEDIA.slice(MEDIA.indexOf('mp4'));
  const option = ([v, l]) => `<option value="${esc(v)}">${esc(l)}</option>`;

  root.innerHTML = `
    <div id="tr-home" class="contents">
      <header class="head"><div><h1>Transcribir</h1><p id="tr-engine">De audio o video a texto, sin salir de tu PC</p></div>
        <button class="btn" id="tr-models-toggle" aria-expanded="false">${icon('cpu')}Modelos</button></header>
      <div class="card list-card" id="tr-models" hidden></div>
      <div class="card hero">
        <div class="drop"><span class="orb">${icon('upload', '')}</span><div class="grow"><b>Arrastra tus audios o videos</b><small>Todos los que quieras: se hacen uno tras otro y se guardan solos.</small></div>
          <button class="btn" id="tr-pick">${icon('folder-open')}Elegir archivos</button></div>
        <div class="files" id="tr-files"></div>
        <div class="fields">
          <label>Modelo<select class="input" id="tr-model"></select></label>
          <label>Idioma<select class="input" id="tr-lang"></select></label>
          <label data-whisper>Nombres propios o marcas<input class="input" id="tr-prompt" placeholder="Proel, MXP…"></label>
          <label data-whisper class="check" style="display:flex"><input type="checkbox" class="switch" id="tr-translate">Traducir al inglés</label>
        </div>
        <div class="actions"><span class="dim" id="tr-hint"></span><button class="btn primary big" id="tr-go">${icon('microphone')}<span>Transcribir</span></button></div>
      </div>
      <div class="card list-card">
        <div class="row spread"><b>Tus transcripciones</b><input class="input slim" id="tr-search" type="search" placeholder="Buscar en los textos" aria-label="Buscar en tus transcripciones"></div>
        <div class="rows" id="tr-list"></div>
      </div>
    </div>
    <div id="tr-view" class="contents" hidden>
      <header class="head"><div class="grow"><button class="link" id="tr-back">Volver a tus transcripciones</button><h1 class="cut" id="tr-title"></h1><p id="tr-meta"></p></div>
        <button class="btn" id="tr-copy">${icon('copy')}Copiar texto</button></header>
      <div class="card"><small style="margin-bottom:10px">Haz clic en una frase para corregirla. Los cambios se guardan solos.</small><div class="editor" id="tr-editor"></div></div>
      <div class="card">
        <div class="setting stack"><span>Exportar como</span><div class="row wrap">
          <select class="input slim" id="tr-format">${FORMATS.map(option).join('')}</select>
          <select class="input slim" id="tr-gran" aria-label="Cómo se divide"><option value="">División automática</option><option value="paragraph">Por párrafo</option><option value="sentence">Por frase</option><option value="subtitle">Por subtítulo</option><option value="word">Por palabra</option></select>
          <label class="check"><input type="checkbox" id="tr-stamps" checked>Tiempos</label>
          <button class="btn primary" id="tr-export">${icon('file-export')}Exportar</button></div></div>
        <div class="setting stack"><span>Poner los subtítulos en el video<small>Quedan fijos en la imagen, listos para redes</small></span><div class="row wrap">
          <select class="input slim" id="sub-size" aria-label="Tamaño"><option value="small">Pequeños</option><option value="medium" selected>Medianos</option><option value="large">Grandes</option></select>
          <select class="input slim" id="sub-pos" aria-label="Posición"><option value="bottom">Abajo</option><option value="middle">Al centro</option><option value="top">Arriba</option></select>
          <select class="input slim" id="sub-look" aria-label="Estilo"><option value="">Blanco</option><option value="yellow">Amarillo</option><option value="boxed">Blanco con caja</option></select>
          <button class="btn" id="sub-go">${icon('movie')}Elegir video</button></div></div>
      </div>
    </div>`;
  const showView = (on) => { $('#tr-view').hidden = !on; $('#tr-home').hidden = on; };

  // ── Modelos ──
  let models = [], gpu = null;
  const busy = {}; // clave → [bajado, total]
  // Con gráfica, el grande tarda casi lo mismo y se equivoca menos.
  const recommended = () => (gpu ? 'cohere2' : 'nano');
  const chosen = () => models.find((m) => m.key === $('#tr-model').value);

  async function loadModels() {
    models = await invoke('models_list');
    const ready = models.filter((m) => m.installed);
    $('#tr-model').innerHTML = ready.map((m) => option([m.key, m.name])).join('') || '<option value="">Ninguno descargado</option>';
    const best = [settings.transcribe_model, recommended(), 'cohere2', 'nano'].find((k) => ready.some((m) => m.key === k));
    if (best) $('#tr-model').value = best;
    renderModels();
    renderOptions();
  }
  function renderModels() {
    $('#tr-models').innerHTML = `<div class="rows">${models.map((m) => `<div class="item"><div class="grow"><div>${esc(m.name)} ${m.key === recommended() ? '<span class="pill gold">Recomendado para tu PC</span>' : ''} ${m.installed ? '<span class="pill ok">Descargado</span>' : ''}</div><small>${esc(m.description)}</small></div>
      ${busy[m.key] ? `<span class="dim">${Math.floor((busy[m.key][0] / (busy[m.key][1] || m.bytes)) * 100)} %</span><button class="btn" data-stop="${m.key}">Cancelar</button>`
        : m.installed ? `<button class="btn" data-del="${m.key}">Borrar</button>` : `<button class="btn" data-get="${m.key}">Descargar, ${fmtSize(m.bytes)}</button>`}</div>`).join('')}</div>`;
  }
  function renderOptions() {
    const whisper = chosen()?.family === 'whisper';
    root.querySelectorAll('[data-whisper]').forEach((el) => (el.style.display = whisper ? '' : 'none'));
    const langs = chosen()?.languages;
    [...$('#tr-lang').options].forEach((o) => (o.disabled = !!langs && o.value !== 'auto' && !langs.includes(o.value)));
    if ($('#tr-lang').selectedOptions[0]?.disabled) $('#tr-lang').value = 'auto';
    $('#tr-hint').textContent = chosen() ? '' : 'La primera vez hay que bajar un modelo.';
  }
  function getModel(key) { busy[key] = [0, 0]; renderModels(); invoke('model_download', { key }); }
  function toggleModels(open) { $('#tr-models').hidden = !open; $('#tr-models-toggle').setAttribute('aria-expanded', open); }

  $('#tr-models-toggle').onclick = () => toggleModels($('#tr-models').hidden);
  $('#tr-models').onclick = async (e) => {
    const { get, stop, del } = e.target.dataset;
    if (get) getModel(get);
    if (stop) invoke('model_cancel', { key: stop });
    if (del && (await ask('¿Borrar este modelo?\nPodrás volver a descargarlo cuando quieras.', 'Borrar modelo'))) { await invoke('model_delete', { key: del }).catch((x) => toast(String(x))); loadModels(); }
  };
  T.event.listen('model', ({ payload: m }) => {
    if (m.status === 'downloading') { busy[m.key] = [m.done, m.total]; renderModels(); return; }
    delete busy[m.key];
    if (m.status === 'error') toast(`No se pudo descargar el modelo: ${m.error}`, 8000);
    if (m.status === 'done') { settings.transcribe_model = m.key; toast('Modelo listo. Ya puedes transcribir.'); }
    loadModels();
  });
  $('#tr-model').onchange = () => { settings.transcribe_model = $('#tr-model').value; MXP.saveSettings(); renderOptions(); };
  $('#tr-lang').onchange = () => { settings.transcribe_language = $('#tr-lang').value; MXP.saveSettings(); };

  // ── Lanzar ──
  /** `items`: [{ source, title }]. Devuelve si se han añadido a la cola. */
  async function transcribe(items) {
    if (!chosen()) {
      const m = models.find((x) => x.key === recommended());
      MXP.showPage('transcribe');
      if (Object.keys(busy).length) toast('El modelo aún se está descargando.');
      else if (await ask(`Para transcribir hace falta un modelo.\n${m.name}: ${fmtSize(m.bytes)}, se baja una sola vez.`, 'Descargar modelo')) { toggleModels(true); getModel(m.key); }
      return false;
    }
    const whisper = chosen().family === 'whisper';
    await MXP.enqueue(items.map((i) => ({ title: i.title, task: {
      type: 'transcribe', source: i.source, model: chosen().key, language: $('#tr-lang').value, session: MXP.session(),
      prompt: whisper ? $('#tr-prompt').value : '', translate: whisper && $('#tr-translate').checked,
    } })));
    return true;
  }

  const files = [];
  function addFiles(paths) {
    const ok = paths.filter((p) => MEDIA.includes(p.split('.').pop().toLowerCase()));
    if (ok.length < paths.length) toast(`${paths.length - ok.length} no son audio ni video y no se han añadido.`);
    files.push(...ok.filter((p) => !files.includes(p)));
    renderFiles();
  }
  function renderFiles() {
    $('#tr-files').innerHTML = files.map((f, i) => `<span class="file"><span class="cut">${esc(name(f))}</span><button class="icon-btn" data-i="${i}" aria-label="Quitar ${esc(name(f))}">${icon('x')}</button></span>`).join('');
    $('#tr-go span').textContent = files.length > 1 ? `Transcribir ${files.length}` : 'Transcribir';
  }
  $('#tr-files').onclick = (e) => { const b = e.target.closest('[data-i]'); if (b) { files.splice(b.dataset.i, 1); renderFiles(); } };
  $('#tr-pick').onclick = async () => { const f = await T.dialog.open({ multiple: true, filters: [{ name: 'Audio y video', extensions: MEDIA }] }); if (f) addFiles(f); };
  $('#tr-go').onclick = async () => {
    if (!files.length) { toast('Elige primero algún archivo.'); return; }
    if (await transcribe(files.map((f) => ({ source: f, title: name(f) })))) { files.length = 0; renderFiles(); }
  };
  addEventListener('mxp:drop', (e) => { if (e.detail.page === 'transcribe') { back(); addFiles(e.detail.paths); } });

  // ── Biblioteca ──
  let library = [];
  async function loadLibrary() {
    const q = $('#tr-search').value.trim();
    const list = await invoke('library_list', { query: q });
    if (q !== $('#tr-search').value.trim()) return; // ya se busca otra cosa
    library = list;
    $('#tr-list').innerHTML = list.map((m, i) => `<div class="item open"><button class="open-area grow" data-open="${i}"><div class="cut">${esc(m.title)}</div><small class="cut">${esc(m.date)}, ${fmtTime(m.duration)}. ${esc(m.text.slice(0, 140))}</small></button>
      <button class="icon-btn" data-del="${i}" aria-label="Borrar ${esc(m.title)}" title="Borrar">${icon('trash')}</button></div>`).join('')
      || `<div class="empty"><b>${q ? 'Sin resultados' : 'Aún no hay transcripciones'}</b>${q ? 'Prueba con otra palabra.' : 'Cada texto se guarda aquí al terminar, con tus correcciones.'}</div>`;
  }
  let searchTimer;
  $('#tr-search').oninput = () => { clearTimeout(searchTimer); searchTimer = setTimeout(loadLibrary, 200); };
  $('#tr-list').onclick = async (e) => {
    const b = e.target.closest('button');
    if (b?.dataset.open) open(library[b.dataset.open].id);
    if (b?.dataset.del) {
      const m = library[b.dataset.del];
      if (await ask(`¿Borrar «${m.title}»?\nSe pierde el texto y tus correcciones. El audio original no se toca.`, 'Borrar')) { await invoke('library_delete', { ids: [m.id] }).catch((x) => toast(String(x))); loadLibrary(); }
    }
  };
  addEventListener('mxp:transcript', loadLibrary);
  addEventListener('mxp:open-transcript', (e) => open(e.detail));

  // ── Editor ──
  let current = null; // { id, title, sentences }
  async function open(id) {
    await savePending();
    try {
      const [sentences, all] = await Promise.all([invoke('library_open', { id }), invoke('library_list', { query: '' })]);
      const meta = all.find((m) => m.id === id);
      current = { id, title: meta.title, sentences };
      $('#tr-title').textContent = meta.title;
      $('#tr-meta').textContent = `${fmtTime(meta.duration)}, ${sentences.length} frases`;
      $('#tr-editor').innerHTML = sentences.map((s, i) => `<div class="sent"><time>${fmtTime(s.start)}</time><span contenteditable="plaintext-only" spellcheck="true" data-i="${i}">${esc(s.text)}</span></div>`).join('')
        || '<span class="dim">No se oye a nadie hablar en este archivo.</span>';
      MXP.showPage('transcribe');
      showView(true);
      document.querySelector('.page').scrollTop = 0;
    } catch (e) { toast(typeof e === 'string' ? e : 'Esa transcripción ya no está en tu biblioteca.'); }
  }
  async function back() { await savePending(); current = null; showView(false); loadLibrary(); }
  $('#tr-back').onclick = back;

  const pending = new Map(); // frase → texto, a la espera de guardarse
  let editTimer;
  function savePending() {
    clearTimeout(editTimer);
    const work = [...pending].map(([sentence, text]) => {
      current.sentences[sentence].text = text;
      return invoke('library_edit', { id: current.id, sentence, text });
    });
    pending.clear();
    return Promise.all(work).catch((e) => toast(`No se pudo guardar la corrección: ${e}`, 8000));
  }
  $('#tr-editor').oninput = (e) => {
    pending.set(Number(e.target.dataset.i), e.target.textContent.replace(/\s+/g, ' ').trim());
    clearTimeout(editTimer);
    editTimer = setTimeout(savePending, 600);
  };
  // Al salir de la frase se guarda ya, sin esperar.
  $('#tr-editor').addEventListener('focusout', () => { if (current) savePending(); });
  $('#tr-editor').onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); e.target.blur(); } };

  $('#tr-copy').onclick = async () => { await savePending(); await navigator.clipboard.writeText(current.sentences.map((s) => s.text).join(' ')); toast('Texto copiado.'); };
  $('#tr-format').onchange = () => { $('#tr-gran').value = ''; };
  $('#tr-export').onclick = async () => {
    await savePending();
    const format = $('#tr-format').value;
    const base = current.title.replace(/\.[a-z0-9]{2,4}$/i, '').replace(/[\\/:*?"<>|]/g, '_');
    const path = await T.dialog.save({ defaultPath: `${base}.${format}`, filters: [{ name: format.toUpperCase(), extensions: [format] }] });
    if (!path) return;
    try {
      await invoke('library_export', { ids: [current.id], format, path, granularity: $('#tr-gran').value || null, stamps: ['srt', 'vtt', 'lrc'].includes(format) || $('#tr-stamps').checked });
      toast('Exportado.');
      MXP.reveal(path);
    } catch (e) { toast(`No se pudo exportar: ${e}`, 8000); }
  };
  $('#sub-go').onclick = async () => {
    await savePending();
    const input = await T.dialog.open({ filters: [{ name: 'Video', extensions: VIDEO }] });
    if (!input) return;
    const look = $('#sub-look').value;
    await MXP.enqueue([{ title: `${name(input)} con subtítulos`, task: { type: 'media', input, format: 'mp4', subtitles: current.id,
      style: { size: $('#sub-size').value, position: $('#sub-pos').value, yellow: look === 'yellow', boxed: look === 'boxed' } } }]);
    toast('Añadido a la cola.');
  };

  MXP.transcribe = transcribe;
  addEventListener('mxp:ready', async () => {
    $('#tr-lang').innerHTML = (await invoke('transcribe_languages')).map(option).join('');
    $('#tr-lang').value = settings.transcribe_language || 'auto';
    await loadModels();
    loadLibrary();
    gpu = await invoke('transcribe_gpu');
    if (gpu) { $('#tr-engine').textContent = `En tu PC, con la gráfica ${gpu}`; loadModels(); }
  });
})();
