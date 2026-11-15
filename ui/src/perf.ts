// Mesures de l'interface (jalon 16), seulement quand l'application est lancée
// avec `INDEXFILES_TRACE=1` : elles s'écrivent dans la trace du Rust (stderr).
// - les tâches longues du JavaScript (plus de 50 ms : l'interface ne répond plus) ;
// - le temps d'affichage d'un dossier ;
// - avec `INDEXFILES_PERF=defile`, un défilement automatique de la vue, et les
//   à-coups mesurés pendant ce défilement ;
// - avec `INDEXFILES_PERF=vue=large` (jalon 17, liste séparée par des virgules),
//   la vue imposée pendant l'essai.
// Sans la variable, rien n'est mesuré ni envoyé.
import { invoke } from "@tauri-apps/api/core";

interface PerfMode {
  trace: boolean;
  scroll: boolean;
  // Jalon 17 : `INDEXFILES_PERF=vue=large` impose la vue de l'explorateur (sans
  // l'enregistrer : le localStorage est celui de l'application installée).
  view: "large" | "small" | "compact" | "list" | null;
}

let mode: PerfMode = { trace: false, scroll: false, view: null };

export async function startPerf(): Promise<PerfMode> {
  try {
    mode = await invoke<PerfMode>("perf_mode");
  } catch {
    mode = { trace: false, scroll: false, view: null };
  }
  if (mode.trace && typeof PerformanceObserver !== "undefined") {
    try {
      new PerformanceObserver((list) => {
        for (const e of list.getEntries()) perf(`tâche longue : ${Math.round(e.duration)} ms`);
      }).observe({ type: "longtask", buffered: true });
    } catch {
      // `longtask` inconnu : tant pis.
    }
  }
  return mode;
}

export const perfOn = () => mode.trace;

export function perf(message: string) {
  if (mode.trace) void invoke("perf_log", { message }).catch(() => {});
}

/** Fait défiler `el` de haut en bas en `ms` millisecondes, par pas de 16 ms, et
 * dit l'écart le plus long entre deux pas (une tâche qui bloque le défilement). */
export async function scrollTest(el: HTMLElement, ms = 6000) {
  if (!mode.scroll) return;
  const steps = Math.round(ms / 16);
  const total = el.scrollHeight - el.clientHeight;
  let last = performance.now();
  let worst = 0;
  let late = 0;
  const started = last;
  for (let i = 1; i <= steps; i++) {
    await new Promise((r) => setTimeout(r, 16));
    const now = performance.now();
    const gap = now - last;
    worst = Math.max(worst, gap);
    if (gap > 50) late += 1;
    last = now;
    el.scrollTop = (total * i) / steps;
    // Une fenêtre cachée ne livre ses événements de défilement que de loin en loin ;
    // une vraie fenêtre en livre un par image affichée : on fait comme elle.
    el.dispatchEvent(new Event("scroll"));
  }
  perf(
    `défilement de ${Math.round(total)} px en ${Math.round(performance.now() - started)} ms : pire écart ${Math.round(worst)} ms, ${late} écart(s) de plus de 50 ms sur ${steps}`,
  );
}
