// Les icônes de Windows (jalon 11), partagées par toute la fenêtre : la liste,
// l'arbre, les résultats. Une demande groupe toutes les clés manquantes du
// moment (les lignes visibles), et chaque clé n'est demandée qu'une fois.
import { reactive } from "vue";
import { explorer, type IconView } from "../api";

export const icons = reactive(new Map<string, IconView>());

const pending = new Set<string>();
const asked = new Set<string>();
let scheduled = false;

/** Demande les icônes de ces clés (sans attendre) ; `icons` se remplit. */
export function want(keys: Iterable<string>) {
  for (const key of keys) {
    if (!asked.has(key)) pending.add(key);
  }
  if (scheduled || pending.size === 0) return;
  scheduled = true;
  queueMicrotask(async () => {
    scheduled = false;
    const batch = [...pending];
    pending.clear();
    batch.forEach((k) => asked.add(k));
    try {
      for (const icon of await explorer.icons(batch)) icons.set(icon.key, icon);
    } catch {
      // Pas d'icône : la pastille de l'extension reste.
      batch.forEach((k) => asked.delete(k));
    }
  });
}

/** La clé d'icône d'un résultat de recherche (même règle que le Rust). */
export function keyOfPath(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  const own = ["exe", "lnk", "ico", "url", "msi", "scr", "cpl", "appref-ms"];
  return own.includes(ext) ? path : `.${ext}`;
}
