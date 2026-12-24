// Páginas Convertir y Comprimir: lista de archivos, opciones y a la cola.
'use strict';
(() => {
  const { T, esc, icon, name, toast, segmented } = MXP;

  const EXT = {
    video: ['mp4', 'mkv', 'mov', 'avi', 'webm', 'wmv', 'flv', 'm4v', 'mpg', 'mpeg', '3gp', 'ts', 'mts'],
    audio: ['mp3', 'wav', 'flac', 'm4a', 'aac', 'ogg', 'opus', 'wma', 'aiff', 'alac'],
    image: ['jpg', 'jpeg', 'png', 'webp', 'avif', 'bmp', 'tif', 'tiff', 'heic', 'heif', 'gif'],
  };
  const TARGETS = {
    video: [['mp4', 'MP4'], ['mp4 (hevc)', 'MP4 HEVC'], ['mkv', 'MKV'], ['mov', 'MOV'], ['webm', 'WEBM'], ['webm (av1)', 'WEBM AV1'], ['gif', 'GIF'], ['mp3', 'Audio MP3'], ['wav', 'Audio WAV']],
    audio: [['mp3', 'MP3'], ['m4a', 'M4A'], ['wav', 'WAV'], ['flac', 'FLAC'], ['ogg', 'OGG']],
    image: [['jpg', 'JPG'], ['png', 'PNG'], ['webp', 'WEBP'], ['avif', 'AVIF'], ['bmp', 'BMP'], ['tiff', 'TIFF']],
  };
  const LABEL = { video: 'Videos a', audio: 'Audios a', image: 'Imágenes a' };
  // [id, título, detalle, nivel, MB]
  const PRESETS = [['whatsapp', 'WhatsApp', 'Máximo 16 MB', 'medium', 16], ['discord', 'Discord', 'Máximo 10 MB', 'medium', 10], ['mail', 'Correo', 'Máximo 25 MB', 'medium', 25],
    ['medium', 'Buena calidad', 'Se nota poco', 'medium'], ['high', 'Ligero', 'Video a 720p', 'high'], ['extreme', 'Mínimo', 'Video a 480p', 'extreme']];
  const typeOf = (p) => { const e = p.split('.').pop().toLowerCase(); return Object.keys(EXT).find((k) => EXT[k].includes(e)); };

  function page(mode, title, sub, verb) {
    const root = document.querySelector(`section[data-page="${mode}"]`);
    const $ = (s) => root.querySelector(s);
    const files = [];
    const target = { video: 'mp4', audio: 'mp3', image: 'jpg' };
    let outDir = null, preset = PRESETS[0], level = 'none';

    root.innerHTML = `
      <header class="head"><div><h1>${title}</h1><p>${sub}</p></div></header>
      <div class="card hero"><div class="drop"><span class="orb">${icon('upload', '')}</span><div class="grow"><b>Arrastra tus archivos</b><small>Video, audio o imágenes, también fotos HEIC del iPhone</small></div>
        <button class="btn" data-pick>${icon('folder-open')}Elegir archivos</button></div><div class="files" data-files></div></div>
      ${mode === 'compress' ? `<div class="presets">${PRESETS.map((p) => `<button class="preset" data-p="${p[0]}"><b>${p[1]}</b><span>${p[2]}</span></button>`).join('')}</div>` : ''}
      <div class="card">
        <div data-targets></div>
        ${mode === 'convert' ? `<div class="setting"><span>Calidad</span><div class="seg" data-level></div></div>
        <div class="setting" data-cut><span>Solo un trozo<small>Vacío es el archivo entero</small></span><div class="row"><input class="input slim time" data-start placeholder="0:00" aria-label="Desde"><span class="dim">a</span><input class="input slim time" data-end placeholder="final" aria-label="Hasta"></div></div>` : ''}
        <div class="setting"><span>Guardar en</span><button class="btn path" data-dest>${icon('folder')}<span>Junto al original</span></button></div>
        <div class="actions"><button class="link" data-clear>Vaciar lista</button><button class="btn primary big" data-go><span>${verb}</span></button></div>
      </div>`;

    function render() {
      $('[data-files]').innerHTML = files.map((f, i) => `<span class="file"><span class="cut" title="${esc(f)}">${esc(name(f))}</span><button class="icon-btn" data-i="${i}" aria-label="Quitar ${esc(name(f))}">${icon('x')}</button></span>`).join('');
      $('[data-go] span').textContent = files.length > 1 ? `${verb} ${files.length}` : verb;
      const types = Object.keys(EXT).filter((t) => files.some((f) => typeOf(f) === t));
      if (mode === 'convert') {
        const box = $('[data-targets]');
        box.innerHTML = (types.length ? types : ['video']).map((t) => `<div class="setting"><span>${LABEL[t]}</span><div class="seg" data-t="${t}"></div></div>`).join('');
        box.querySelectorAll('.seg').forEach((el) => segmented(el, TARGETS[el.dataset.t], target[el.dataset.t], (v) => (target[el.dataset.t] = v)));
        $('[data-cut]').hidden = types.length === 1 && types[0] === 'image';
      }
      root.querySelectorAll('.preset').forEach((b) => { b.classList.toggle('on', b.dataset.p === preset[0]); b.setAttribute('aria-pressed', b.dataset.p === preset[0]); });
    }
    function add(paths) {
      const ok = paths.filter(typeOf);
      if (ok.length < paths.length) toast(`${paths.length - ok.length} no son video, audio ni imagen y no se han añadido.`);
      files.push(...ok.filter((p) => !files.includes(p)));
      render();
    }

    root.addEventListener('click', (e) => {
      const p = e.target.closest('.preset');
      if (p) { preset = PRESETS.find((x) => x[0] === p.dataset.p); render(); }
      const x = e.target.closest('[data-files] [data-i]');
      if (x) { files.splice(x.dataset.i, 1); render(); }
    });
    $('[data-pick]').onclick = async () => { const sel = await T.dialog.open({ multiple: true, filters: [{ name: 'Video, audio e imágenes', extensions: Object.values(EXT).flat() }] }); if (sel) add(sel); };
    $('[data-clear]').onclick = () => { files.length = 0; render(); };
    $('[data-dest]').onclick = async () => { outDir = await T.dialog.open({ directory: true }); $('[data-dest] span').textContent = outDir || 'Junto al original'; };
    $('[data-go]').onclick = async () => {
      if (!files.length) { toast('Elige primero algún archivo.'); return; }
      let cut = {};
      try { if (mode === 'convert') cut = MXP.parseRange($('[data-start]').value, $('[data-end]').value); } catch (e) { toast(e.message); return; }
      const n = files.length;
      await MXP.enqueue(files.splice(0).map((input) => {
        const t = typeOf(input);
        const how = mode === 'convert' ? { format: target[t], level, ...(t === 'image' ? {} : cut) } : { level: preset[3], target_mb: (t === 'video' && preset[4]) || null };
        return { title: name(input), task: { type: 'media', input, output_dir: outDir, ...how } };
      }));
      if (mode === 'convert') $('[data-start]').value = $('[data-end]').value = '';
      render();
      toast(n === 1 ? 'Añadido a la cola.' : `${n} añadidos a la cola.`);
    };
    if (mode === 'convert') segmented($('[data-level]'), [['none', 'Máxima'], ['medium', 'Buena, pesa menos']], level, (v) => (level = v));
    addEventListener('mxp:drop', (e) => { if (e.detail.page === mode) add(e.detail.paths); });
    render();
  }

  page('convert', 'Convertir', 'Cambia de formato o recorta video, audio e imágenes', 'Convertir');
  page('compress', 'Comprimir', 'Reduce el peso para enviarlo por donde quieras', 'Comprimir');
})();
