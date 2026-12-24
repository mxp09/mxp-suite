// Video + MP3 + texto desde un enlace, y 3 audios en lote; se corrige uno mientras terminan los otros.
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const $ = (s) => document.querySelector(s);
const R = [];
const S = '%DIR%/'; // carpeta con a1.wav, a4.wav y a5.wav (voz)
MXP.settings.output_dir = S + 'out';
const go = async (mode) => {
  $('#url').value = 'https://www.youtube.com/watch?v=jNQXAC9IVRw';
  $('#url').dispatchEvent(new InputEvent('input', { inputType: 'insertFromPaste' }));
  $(`.mode[data-mode=${mode}]`).click();
  await sleep(200);
  $('#go').click();
  for (let i = 0; i < 200 && $('#url').value; i++) await sleep(100);
};
$('#nav [data-page=download]').click();
await go('video'); await go('audio'); await go('text');
$('#nav [data-page=transcribe]').click();
dispatchEvent(new CustomEvent('mxp:drop', { detail: { page: 'transcribe', paths: [1, 4, 5].map((n) => `${S}a${n}.wav`) } }));
await sleep(300);
R.push(`archivos: ${document.querySelectorAll('#tr-files .file').length}, modelo: ${$('#tr-model').value}, ${$('#tr-engine').textContent}`);
$('#tr-go').click();
await sleep(500);
const J = () => [...MXP.jobs.values()].map((e) => e.job);
let first;
for (let i = 0; i < 400 && !first; i++) { first = J().find((j) => j.transcript); await sleep(100); }
$(`.job[data-id="${first.id}"] [data-act=text]`).click();
await sleep(600);
const sp = $('#tr-editor span');
sp.textContent = 'CORREGIDO ' + sp.textContent;
sp.dispatchEvent(new InputEvent('input', { bubbles: true }));
R.push(`pendientes al corregir: ${J().filter((j) => ['waiting', 'running'].includes(j.state)).length}`);
for (let i = 0; i < 400 && J().some((j) => ['waiting', 'running'].includes(j.state)); i++) await sleep(100);
R.push(`el editor sigue con lo mio: ${$('#tr-editor span').textContent.startsWith('CORREGIDO')}`);
$('#tr-back').click();
await sleep(500);
R.push(`biblioteca: ${(await MXP.invoke('library_list', { query: '' })).length}, con mi correccion: ${(await MXP.invoke('library_list', { query: 'corregido' })).length}`);
for (const j of J()) R.push(`${j.state} | ${j.title} | ${j.file || j.transcript || JSON.stringify(j.error)}`);
return R.join('\n');
