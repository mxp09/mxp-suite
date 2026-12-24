// 2.000 trabajos en la cola: tiene que pintarse y avanzar sin congelar la ventana.
const $ = (s) => document.querySelector(s);
const R = [];
// Pintado con 2.000 trabajos (solo en pantalla)
const fake = Array.from({ length: 2000 }, (_, i) => ({ id: 1e6 + i, title: `Video de prueba ${i}`, state: i < 3 ? 'running' : 'waiting', percent: 0, message: 'Descargando', task: {} }));
let t = performance.now(); MXP.upsert(fake); void $('#queue').offsetHeight; R.push(`2.000 en cola: ${(performance.now() - t).toFixed(0)} ms`);
t = performance.now(); for (let i = 1; i <= 50; i++) { MXP.upsert([{ ...fake[0], percent: i, speed: 5e6 }]); void $('#queue').offsetHeight; } R.push(`cada aviso de progreso: ${((performance.now() - t) / 50).toFixed(1)} ms`);
for (const f of fake) { MXP.jobs.get(f.id).el.remove(); MXP.jobs.delete(f.id); }
return R.join('\n');
