// L'arbre des dossiers (jalon 11) : les lecteurs comme racines, les
// sous-dossiers lus à la demande (en dépliant), et le dossier affiché déplié
// jusqu'à lui.
import { reactive } from "vue";
import { explorer, type PlaceView } from "../api";

export interface TreeNode {
  name: string;
  path: string;
  /** `null` : pas encore lus. */
  children: TreeNode[] | null;
  open: boolean;
  loading: boolean;
  /** Lecteur : place libre et totale. */
  free?: number | null;
  total?: number | null;
}

export const roots: TreeNode[] = reactive([]);

/** Les enfants lus (une fonction : TypeScript ne voit pas que `load` les a remplis). */
function kids(node: TreeNode): TreeNode[] {
  return node.children ?? [];
}

/** Les montrer aussi, les dossiers cachés ? (suit Ctrl+H) */
let showHidden = false;

export function setRoots(drives: PlaceView[]) {
  roots.splice(
    0,
    roots.length,
    ...drives.map((d) => ({
      name: d.name,
      path: d.path,
      children: null,
      open: false,
      loading: false,
      free: d.free,
      total: d.total,
    })),
  );
}

async function load(node: TreeNode) {
  if (node.children || node.loading) return;
  node.loading = true;
  try {
    const dirs = await explorer.subdirs(node.path, showHidden);
    node.children = dirs.map((d) => ({ name: d.name, path: d.path, children: null, open: false, loading: false }));
  } catch {
    // Illisible (accès refusé, lecteur vide) : pas d'enfants.
    node.children = [];
  } finally {
    node.loading = false;
  }
}

export async function toggle(node: TreeNode) {
  node.open = !node.open;
  if (node.open) await load(node);
}

/** Relit tout l'arbre (fichiers cachés montrés ou non). Les dossiers ouverts
 * restent ouverts. */
export async function reload(hidden: boolean) {
  showHidden = hidden;
  const reopen = async (nodes: TreeNode[]) => {
    for (const node of nodes) {
      const wasOpen = node.open;
      node.children = null;
      if (wasOpen) {
        await load(node);
        await reopen(kids(node));
      }
    }
  };
  await reopen(roots);
}

const same = (a: string, b: string) => a.toLowerCase().replace(/\\+$/, "") === b.toLowerCase().replace(/\\+$/, "");
const under = (path: string, dir: string) => {
  const d = dir.toLowerCase().replace(/\\+$/, "") + "\\";
  return path.toLowerCase().startsWith(d);
};

/** Déplie l'arbre jusqu'à `dir` (le dossier affiché). */
export async function reveal(dir: string) {
  let level: TreeNode[] = roots;
  for (;;) {
    const node = level.find((n) => same(n.path, dir) || under(dir, n.path));
    if (!node || same(node.path, dir)) return;
    await load(node);
    node.open = true;
    level = kids(node);
  }
}

/** Après un changement sur le disque (création, transfert) : relire les
 * enfants de ce dossier s'ils l'ont déjà été. */
export async function refresh(dir: string) {
  const find = (nodes: TreeNode[]): TreeNode | undefined => {
    for (const n of nodes) {
      if (same(n.path, dir)) return n;
      if (n.children && under(dir, n.path)) return find(n.children);
    }
    return undefined;
  };
  const node = find(roots);
  if (!node?.children) return;
  const open = new Set(node.children.filter((c) => c.open).map((c) => c.path));
  node.children = null;
  await load(node);
  for (const child of kids(node)) {
    if (open.has(child.path)) {
      child.open = true;
      await load(child);
    }
  }
}
