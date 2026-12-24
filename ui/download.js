// Página Descargar: enlace, vista previa, listas y opciones.
'use strict';
(() => {
  const { T, invoke, $, $$, esc, icon, fmtTime, toast, settings, segmented } = MXP;

  const QUALITIES = [['', 'Máxima'], ['2160', '4K'], ['1440', '2K'], ['1080', '1080p'], ['720', '720p'], ['480', '480p'], ['360', '360p']];
  const same = (list) => list.map((x) => [x, x]);
  const links = () => $('#url').value.split(/\s+/).filter((l) => /^https?:\/\/\S+\.\S+/i.test(l));

  // ── Opciones ──
  let current = null; // el enlace que se está viendo: { url, info, ready }
  /** Un enlace que solo tiene fotos manda sobre el modo elegido. */
  const mode = () => (current?.info?.photos ? 'photos' : settings.mode);
  function renderMode() {
    $$('.mode').forEach((b) => { const on = b.dataset.mode === mode(); b.disabled = !on && !!current?.info?.photos; b.classList.toggle('on', on); b.setAttribute('aria-checked', on); });
    $$('[data-for]').forEach((el) => (el.hidden = !el.dataset.for.split(' ').includes(mode())));
    if (['WAV', 'FLAC'].includes(settings.audio_format)) $('#bitrate-row').hidden = true;
    const q = QUALITIES.find(([v]) => v === settings.resolution_height);
    $('#mode-video').textContent = `${settings.video_format}, ${q[1].toLowerCase()}`;
    $('#mode-audio').textContent = $('#bitrate-row').hidden && settings.mode === 'audio' ? settings.audio_format : `${settings.audio_format}, ${parseInt(settings.audio_bitrate)} kbps`;
    $('#out-dir span').textContent = settings.output_dir;
    $('#out-dir').title = settings.output_dir;
    $('#cookies-file span').textContent = settings.cookies_file ? MXP.name(settings.cookies_file) : 'Archivo cookies.txt';
    MXP.saveSettings();
  }

  function setup() {
    const s = settings;
    if (!['video', 'audio', 'text', 'photos'].includes(s.mode)) s.mode = s.mode === 'audio_only' ? 'audio' : 'video';
    s.video_format ||= 'MP4';
    s.audio_format ||= 'MP3';
    s.audio_bitrate = `${parseInt(s.audio_bitrate) || 320} kbps`;
    s.resolution_height = String(s.resolution_height ?? '1080');
    if (!QUALITIES.some(([v]) => v === s.resolution_height)) s.resolution_height = '1080';
    const bind = (key, map = (v) => v) => (v) => { s[key] = map(v); renderMode(); };
    segmented($('#quality'), QUALITIES, s.resolution_height, bind('resolution_height'));
    segmented($('#video-format'), same(['MP4', 'MKV', 'WEBM', 'MOV']), s.video_format, bind('video_format'));
    segmented($('#audio-format'), same(['MP3', 'M4A', 'WAV', 'FLAC', 'OPUS']), s.audio_format, bind('audio_format'));
    segmented($('#audio-bitrate'), ['320', '256', '192', '128'].map((v) => [v, `${v} kbps`]), String(parseInt(s.audio_bitrate)), bind('audio_bitrate', (v) => `${v} kbps`));
    $('#cookies-browser').value = s.cookies_browser || '';
    renderMode();
    preview();
  }

  $('#modes').onclick = (e) => { const b = e.target.closest('.mode'); if (b) { settings.mode = b.dataset.mode; renderMode(); } };
  $('#cookies-browser').onchange = (e) => { settings.cookies_browser = e.target.value; renderMode(); preview(true); };
  $('#cookies-file').onclick = async () => {
    settings.cookies_file = (await T.dialog.open({ filters: [{ name: 'cookies.txt', extensions: ['txt'] }] })) || '';
    renderMode();
  };
  $('#out-dir').onclick = async () => {
    const dir = await T.dialog.open({ directory: true, defaultPath: settings.output_dir });
    if (dir) { settings.output_dir = dir; renderMode(); }
  };
  $('#open-folder').onclick = () => invoke('open_file', { path: settings.output_dir }).catch((e) => toast(String(e)));
  $('#text-options').onclick = () => MXP.showPage('transcribe');

  // ── Vista previa ──
  function paint(info, state = '') {
    const top = Math.max(0, ...(info?.qualities || []));
    const bits = info ? [info.uploader, fmtTime(info.duration), info.extractor_key?.replace(/^Youtube.*/, 'YouTube'), top && `Hasta ${top}p`, info.photos && (info.photos === 1 ? '1 foto' : `${info.photos === 100 ? 'Más de 100' : info.photos} fotos`)].filter(Boolean) : [];
    const thumb = /^https:\/\//.test(info?.thumbnail || '') ? info.thumbnail : '';
    $('#preview').innerHTML = `<div class="thumb">${thumb ? '' : icon('movie', '')}</div><div class="info">
      ${info?.title ? `<div class="title">${esc(info.title)}</div>` : ''}
      ${bits.length ? `<div class="row wrap">${bits.map((b) => `<span class="pill">${esc(b)}</span>`).join('')}</div>` : ''}${state}</div>`;
    if (thumb) $('.thumb').style.backgroundImage = `url("${thumb.replace(/["\\\s]/g, encodeURIComponent)}")`;
    // Las calidades que este video no tiene se ven apagadas.
    $$('#quality button').forEach((b) => (b.disabled = top > 0 && Number(b.dataset.v) > top));
  }

  function preview(force) {
    const list = links();
    $('#url-clear').hidden = !$('#url').value;
    $('#go span').textContent = list.length > 1 ? `Descargar ${list.length}` : 'Descargar';
    if (!force && current?.url === list[0] && list.length === 1) return;
    current = null;
    renderMode();
    closePlaylist();
    if (list.length !== 1) {
      paint(null, `<span class="dim">${list.length ? `${list.length} enlaces listos para descargar.` : 'Aquí verás el video antes de descargarlo.'}</span>`);
      return;
    }
    const me = (current = { url: list[0] });
    const mine = () => current === me;
    paint(null, '<span class="dim">Buscando el video…</span>');
    invoke('link_quick', { url: me.url }).then((q) => { if (q && mine() && !me.info) paint(q, '<span class="dim">Mirando calidades…</span>'); });
    me.ready = invoke('link_analyze', { url: me.url, session: MXP.session() }).then((info) => {
      me.info = info;
      if (!mine()) return;
      paint(info);
      renderMode();
      if (info.is_playlist) openPlaylist(me.url);
    }, (e) => {
      if (mine()) paint(null, `<span class="bad">${esc(e.message)}</span><small>${esc(e.hint)}</small>`);
    });
  }

  let debounce;
  const grow = () => { const u = $('#url'); u.style.height = '44px'; u.style.height = `${Math.min(u.scrollHeight, 150)}px`; };
  $('#url').oninput = (e) => { grow(); $('#offer').hidden = true; clearTimeout(debounce); debounce = setTimeout(preview, e.inputType === 'insertFromPaste' ? 0 : 500); };
  $('#url').onkeydown = (e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); $('#go').click(); } };
  function setUrl(text) { $('#url').value = text.trim(); $('#offer').hidden = true; grow(); preview(); }
  $('#url-clear').onclick = () => { setUrl(''); $('#url').focus(); };
  $('#paste').onclick = async () => {
    const text = await T.clipboardManager.readText().catch(() => '');
    if (text?.trim()) setUrl(text); else toast('No hay texto copiado.');
  };
  addEventListener('mxp:url', (e) => setUrl(e.detail));

  // Al volver a la ventana con un enlace recién copiado, se ofrece usarlo.
  let offered = '';
  addEventListener('focus', async () => {
    if (MXP.page !== 'download' || $('#url').value) return;
    const text = ((await T.clipboardManager.readText().catch(() => '')) || '').trim();
    if (!/^https?:\/\/\S+$/.test(text) || text === offered) return;
    offered = text;
    $('#offer').textContent = `Usar el enlace que has copiado: ${text}`;
    $('#offer').hidden = false;
    $('#offer').onclick = () => setUrl(text);
  });

  // ── Listas y canales: los videos van llegando ──
  let entries = null, skipped = new Set(), loading = false;
  function closePlaylist() {
    if (entries) invoke('playlist_close');
    entries = null;
    $('#playlist').hidden = true;
  }
  function openPlaylist(url) {
    entries = []; skipped = new Set(); loading = true;
    $('#pl-items').innerHTML = '';
    $('#pl-filter').value = '';
    $('#playlist').hidden = false;
    countPlaylist();
    invoke('playlist_open', { url, session: MXP.session() });
  }
  function countPlaylist() {
    const n = entries.length - skipped.size;
    $('#pl-count').textContent = `${n} de ${entries.length} videos${loading ? ', cargando…' : ''}`;
    $('#pl-all').checked = !skipped.size;
    $('#go span').textContent = `Descargar ${n}`;
  }
  T.event.listen('playlist', ({ payload: p }) => {
    if (!entries || p.url !== current?.url) return;
    const from = entries.length;
    entries.push(...p.items);
    loading = !p.done;
    const q = $('#pl-filter').value.toLowerCase();
    $('#pl-items').insertAdjacentHTML('beforeend', p.items.map((e, i) => `<label class="item" ${e.title.toLowerCase().includes(q) ? '' : 'hidden'}><input type="checkbox" data-i="${from + i}" checked>
      <span class="grow cut">${esc(e.title)}</span><span class="dim">${fmtTime(e.duration)}</span></label>`).join(''));
    if (p.error) toast(`${p.error.message} ${p.error.hint}`, 8000);
    countPlaylist();
  });
  $('#pl-items').onchange = (e) => { const i = Number(e.target.dataset.i); if (e.target.checked) skipped.delete(i); else skipped.add(i); countPlaylist(); };
  $('#pl-filter').oninput = (e) => { const q = e.target.value.toLowerCase(); $$('#pl-items .item').forEach((el, i) => (el.hidden = !entries[i].title.toLowerCase().includes(q))); };
  // "Todos" actúa sobre lo que se ve: filtrar y desmarcar quita solo esos.
  $('#pl-all').onchange = (e) => {
    $$('#pl-items .item:not([hidden]) input').forEach((c) => { c.checked = e.target.checked; const i = Number(c.dataset.i); if (c.checked) skipped.delete(i); else skipped.add(i); });
    countPlaylist();
  };

  // ── Descargar ──
  function request() {
    const audio = mode() === 'audio', photos = mode() === 'photos';
    return {
      kind: mode(), quality: audio ? null : Number(settings.resolution_height) || null,
      format: photos ? 'fotos' : (audio ? settings.audio_format : settings.video_format).toLowerCase(), audio_bitrate: parseInt(settings.audio_bitrate),
      output_dir: settings.output_dir, session: MXP.session(), ...MXP.parseRange($('#trim-start').value, $('#trim-end').value),
      subtitles: (!audio && !photos && $('#subs').value) || null, skip_sponsors: $('#sponsors').checked, split_chapters: $('#chapters').checked,
    };
  }

  $('#go').onclick = async () => {
    const list = links();
    if (!list.length) { toast($('#url').value.trim() ? 'Eso no parece un enlace. Tiene que empezar por https://' : 'Pega primero un enlace.'); $('#url').focus(); return; }
    $('#go').disabled = true;
    try {
      // Con un solo enlace se espera al análisis: puede ser una lista entera.
      if (list.length === 1 && current?.url === list[0]) await current.ready;
      let base;
      try { base = mode() === 'text' ? null : request(); } catch (e) { toast(e.message); $('#more').open = true; return; }
      const items = entries ? entries.filter((_, i) => !skipped.has(i)) : list.map((url) => ({ url, title: (list.length === 1 && current?.info?.title) || url, item: null }));
      if (!items.length) { toast(loading ? 'La lista aún está cargando.' : 'Marca al menos un video.'); return; }
      if (!base) { if (!(await MXP.transcribe(items.map((e) => ({ source: e.url, title: e.title }))))) return; }
      else await MXP.enqueue(items.map((e) => ({ title: e.title, task: { type: 'download', ...base, url: e.url, item: e.item, batch: items.length } })));
      setUrl('');
      // Un corte vale para un video: que no se cuele en el siguiente.
      $('#trim-start').value = $('#trim-end').value = '';
      toast(items.length === 1 ? 'Añadido a la cola.' : `${items.length} añadidos a la cola.`);
    } finally { $('#go').disabled = false; }
  };

  addEventListener('mxp:ready', setup);
})();
