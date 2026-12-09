// Faux pont Tauri pour rendre l'interface hors écran (Chrome headless).
// Données entièrement inventées. Paramètres : ?win=explorer|main&scene=...&phase=...
(function () {
  const q = new URLSearchParams(location.search);
  const win = q.get("win") || "explorer";
  const scene = q.get("scene") || "list";
  const phase = q.get("phase") || "watching";
  try { localStorage.clear(); } catch {}
  const T = ROOT() + "\\S5 Thermodynamique";
  // Jalon 14 : `start=home` (l'accueil), `deep=1` (10 niveaux), `view=list|small`.
  const DEEP = T + "\\TD\\TD4 cycles\\Données brutes\\Essais\\Série B\\Banc 2\\Capteurs\\Brut";
  // Jalon 22 : `dl=1` ouvre Téléchargements (rangé par date) ; `dlview=journal|list…`
  // y impose une vue ; la dernière visite date d'hier, 18 h.
  const DL = "C:\\Users\\camille\\Downloads";
  const startDir = q.get("dl") ? DL : q.get("deep") ? DEEP : q.get("root") ? ROOT() : T;
  if (q.get("dlview")) localStorage.setItem("indexfiles.explorer.folders", JSON.stringify({ [DL.toLowerCase()]: { view: q.get("dlview"), collapsed: q.get("dlclosed") ? q.get("dlclosed").split(",") : [], basis: q.get("dlbasis") || undefined } }));
  { const y = new Date(); y.setDate(y.getDate() - 1); y.setHours(18, 20, 0, 0); localStorage.setItem("indexfiles.explorer.visits", JSON.stringify({ [DL.toLowerCase()]: y.getTime() })); }
  if (q.get("start") !== "home") {
    localStorage.setItem("indexfiles.explorer.tabs", JSON.stringify(q.get("tabs") ? { dirs: [null, T, "D:\\Projets\\robot-suiveur"], active: 1 } : { dirs: [startDir], active: 0 }));
  }
  if (q.get("view")) localStorage.setItem("indexfiles.explorer", JSON.stringify({ options: { showHidden: false, sort: "name", descending: false }, view: q.get("view") }));
  function ROOT() { return "C:\\Users\\camille\\Documents\\Cours"; }
  let favPaths = q.get("favs") === "0" ? [] : [ROOT() + "\\S5 Thermodynamique", ROOT() + "\\S6 Automatique", DL, q.get("favs") === "absent" ? "E:\\Stage" : ROOT() + "\\Stage"];
  function favView() { return favPaths.map((p) => ({ path: p, name: p.split("\\").pop(), exists: !p.startsWith("E:") })); }

  const callbacks = new Map();
  let cbId = 1;
  const handlers = {}; // event -> [handlerId]
  const svg = (s) => "data:image/svg+xml," + encodeURIComponent(s);
  const doc = (c, t) => svg(`<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><path d='M7 3h12l7 7v19H7z' fill='#fff' stroke='#999'/><path d='M19 3v7h7' fill='none' stroke='#999'/><rect x='4' y='15' width='17' height='9' rx='1' fill='${c}'/><text x='12.5' y='22' font-size='6.5' font-family='Arial' font-weight='bold' fill='#fff' text-anchor='middle'>${t}</text></svg>`);
  const ICONS = {
    dir: svg(`<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><path d='M2 7h11l3 3h14v17H2z' fill='#e8b12e'/><path d='M2 12h28v15H2z' fill='#f6c94a'/></svg>`),
    ".pdf": doc("#d23b2f", "PDF"),
    ".docx": doc("#2b5cb8", "W"),
    ".pptx": doc("#c4502a", "P"),
    ".xlsx": doc("#21794a", "X"),
    ".md": doc("#555", "MD"),
    ".txt": doc("#777", "TXT"),
    ".py": doc("#3572a5", "PY"),
    ".png": doc("#8a4fb5", "PNG"),
    ".zip": doc("#9a7a20", "ZIP"),
  };
  const TYPES = { dir: "Dossier de fichiers", ".pdf": "Document Adobe Acrobat", ".docx": "Document Microsoft Word", ".pptx": "Présentation Microsoft PowerPoint", ".xlsx": "Feuille de calcul Microsoft Excel", ".md": "Fichier source Markdown", ".txt": "Document texte", ".py": "Python File", ".png": "Fichier PNG", ".zip": "Dossier compressé" };

  const now = Date.now();
  const day = 86400000;
  let n = 0;
  function E(name, o = {}) {
    const dir = !!o.dir;
    const dot = name.lastIndexOf(".");
    const ext = !dir && dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
    return {
      name, path: (o.base || ROOT() + "\\S5 Thermodynamique") + "\\" + name, dir,
      size: dir ? 0 : (o.size ?? 1000 * (37 + (n++ * 7919) % 9000)),
      modified: now - (o.ago ?? (n * 1.7)) * day, created: now - (o.ago ?? (n * 1.7)) * day, ext,
      hidden: !!o.hidden, system: false, link: !!o.link, valid: true,
      index: { state: o.state || (dir ? "inside" : ["pdf", "docx", "pptx", "md", "txt", "py"].includes(ext) ? "indexed" : "unsupported"), reason: o.reason || null },
      icon: dir ? "dir" : "." + ext,
    };
  }
  const thermo = [
    E("CM", { dir: true, ago: 0.2 }), E("TD", { dir: true, ago: 1 }), E("TP", { dir: true, ago: 6 }), E("Annales", { dir: true, ago: 40 }),
    E("Chapitre 1 - Premier principe.pdf", { size: 2_480_000, ago: 30 }),
    E("Chapitre 2 - Second principe et entropie.pdf", { size: 3_912_000, ago: 23 }),
    E("Chapitre 3 - Machines thermiques, cycles de Carnot, Rankine et Brayton (version corrigée).pdf", { size: 5_120_000, ago: 16 }),
    E("Fiche de révision.md", { size: 8_400, ago: 0.1 }),
    E("Formulaire partiel.docx", { size: 54_000, ago: 3 }),
    E("Présentation projet échangeur.pptx", { size: 12_400_000, ago: 2 }),
    E("calcul_rendement.py", { size: 3_100, ago: 4 }),
    E("diagramme T-s.png", { size: 412_000, ago: 9 }),
    E("notes vrac.txt", { size: 1_200, ago: 0.5, state: "pending" }),
    E("scan TD4 corrigé.pdf", { size: 8_700_000, ago: 11, state: "failed", reason: "PDF scanné sans texte (active l'OCR)" }),
    E("Mesures TP2.xlsx", { size: 23_000, ago: 7 }),
    E("archives-2024.zip", { size: 48_000_000, ago: 200 }),
    E("desktop.ini", { size: 282, ago: 300, hidden: true }),
  ];
  // Jalon 22 : un dossier Téléchargements (âges en jours).
  const dl = (name, ago, size, o = {}) => E(name, { base: DL, ago, size, ...o });
  const downloads = () => [
    dl("dataset_projet.zip.crdownload", 0.01, 412_000_000),
    dl("TD4_corrige.pdf", 0.09, 312_000), dl("photo_tableau.png", 0.13, 2_100_000),
    dl("Calendrier universitaire 2026-2027.pdf", 0.95, 86_000), dl("slides_cours7.pptx", 1.1, 4_000_000),
    dl("Presentation_groupe (3).pptx", 2.1, 2_513_000), dl("Presentation_groupe (2).pptx", 3.2, 2_490_000), dl("Presentation_groupe.pptx", 5.3, 2_300_000),
    dl("notes.txt", 4.1, 5_000), dl("installeur-outil-1.0.0.exe", 4.9, 121_000_000), dl("Rapport_stage_v2.docx", 5.2, 174_000),
    dl("TP5_enonce.pdf", 6.2, 102_000), dl("TP5.py", 6.3, 66_000), dl("sujet_projet.pdf", 7.1, 2_663_000), dl("grille_evaluation.docx", 8.0, 26_000),
    dl("Lab_reseau_v9.zip", 13.2, 353_000), dl("ML_devoir4.py", 13.4, 74_000), dl("archive_sauvegarde.zip", 15.0, 106_000),
    dl("Jeu_Installer.exe", 9.4, 33_115_000), dl("Mesures (1).xlsx", 40, 23_000), dl("Mesures.xlsx", 41, 22_000), dl("vieux_cours.pdf", 400, 1_200_000),
    dl("TP5_fichiers", 6.2, 0, { dir: true }), dl("photos_sortie", 16, 0, { dir: true }), dl("projet-web-main", 61, 0, { dir: true }),
  ];
  const crumbs = (dir) => {
    const parts = dir.split("\\");
    const out = [];
    let acc = "";
    parts.forEach((p, i) => { acc = i === 0 ? p + "\\" : (acc.endsWith("\\") ? acc : acc + "\\") + p; out.push({ name: i === 0 ? "Windows (C:)" : p, path: acc }); });
    return out;
  };
  function listing(path) {
    const empty = scene === "empty";
    const dir = path.replace(/\\$/, "") || ROOT();
    if (scene === "many") return { dir, parent: dir.slice(0, dir.lastIndexOf("\\")) || null, crumbs: crumbs(dir), entries: Array.from({ length: 1000 }, (_, i) => E(`Photo banc ${String(i + 1).padStart(4, "0")}.jpg`, { size: 2_000_000 + i * 997, ago: i / 9 })), hidden: 0, unreadable: 0, truncated: 0, searchable: true, select: null };
    if (scene === "long") return { dir, parent: null, crumbs: crumbs(dir), entries: Array.from({ length: 300 }, (_, i) => E(`Mesure ${String(i + 1).padStart(3, "0")} - essai de traction.txt`, { size: 1000 + i * 37, ago: i / 3 })), hidden: 0, unreadable: 0, truncated: 0, searchable: true, select: null };
    if (dir === DL) return { dir, parent: "C:\\Users\\camille", crumbs: crumbs(dir), entries: downloads(), hidden: 0, unreadable: 0, truncated: 0, searchable: false, select: null };
    const entries = empty ? [] : dir.endsWith("Cours") ? ["S5 Thermodynamique", "S5 Électronique numérique", "S5 Mécanique des fluides", "S6 Automatique", "Anglais", "Stage"].map((x, i) => E(x, { dir: true, base: dir, ago: i * 3 + 1 })) : thermo.filter((e) => !e.hidden);
    return { dir, parent: dir.slice(0, dir.lastIndexOf("\\")) || null, crumbs: crumbs(dir), entries, hidden: empty ? 0 : 1, unreadable: 0, truncated: 0, searchable: phase !== "noFolder", select: null };
  }
  const hit = (doc, name, folder, location, page, line) => ({ doc, path: ROOT() + "\\S5 Thermodynamique\\" + name, name, folder, ext: name.split(".").pop(), location, page, line, score: 1, isDir: false });
  const dirHit = (name, folder) => ({ ...hit(4294967295, name, folder, null, null, null), ext: "", isDir: true });
  const status = { phase, roots: phase === "noFolder" ? [] : [ROOT()], docs: 4821, generation: 3, ocr: false, message: phase === "error" ? "dossier indexé introuvable : C:\\Users\\camille\\Documents\\Cours" : phase === "readOnly" ? "un autre programme écrit déjà l'index" : null };

  // --- Jalon 14 : fausses vignettes (SVG) et faux accueil
  function pageSvg(n, small) {
    const lines = Array.from({ length: small ? 9 : 22 }, (_, i) => `<rect x='40' y='${120 + i * 30}' width='${i % 5 === 4 ? 260 : 520}' height='9' fill='#c7ccd4'/>`).join("");
    return svg(`<svg xmlns='http://www.w3.org/2000/svg' width='600' height='848' viewBox='0 0 600 848'><rect width='600' height='848' fill='#fff'/><rect x='40' y='50' width='330' height='26' fill='#1d2330'/>${lines}<rect x='40' y='${small ? 420 : 820 - 140}' width='520' height='110' fill='#e4e8ee'/><text x='300' y='830' font-size='16' font-family='Arial' fill='#888' text-anchor='middle'>${n}</text></svg>`);
  }
  const slideSvg = svg(`<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 320 180'><rect width='320' height='180' fill='#c4572a'/><rect x='20' y='22' width='170' height='16' fill='#fff'/><rect x='20' y='60' width='130' height='90' fill='#ffffffd9'/><rect x='170' y='64' width='120' height='7' fill='#ffffffcc'/><rect x='170' y='82' width='120' height='7' fill='#ffffffcc'/><rect x='170' y='100' width='80' height='7' fill='#ffffffcc'/></svg>`);
  const photoSvg = svg(`<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 320 214'><rect width='320' height='214' fill='#cfd8e0'/><rect x='24' y='104' width='272' height='88' fill='#8b98a5'/><circle cx='104' cy='88' r='42' fill='#e9eef2' stroke='#5b6773' stroke-width='6'/><path d='M104 88 L128 64' stroke='#d0453a' stroke-width='6'/><rect x='190' y='40' width='100' height='56' fill='#2b2f38'/><path d='M198 80 l16 -12 l16 8 l16 -18 l22 14' fill='none' stroke='#3fc9a3' stroke-width='3'/></svg>`);
  function fakeThumb(path, size) {
    const ext = path.includes(".") ? path.split(".").pop().toLowerCase() : "";
    const base = { path, width: size, height: size, skipped: false };
    if (ext === "pdf" || ext === "docx" || ext === "md") return { ...base, image: pageSvg(1, true), real: true };
    if (ext === "pptx") return { ...base, image: slideSvg, real: true };
    if (["png", "jpg", "jpeg"].includes(ext)) return { ...base, image: photoSvg, real: true };
    if (!ext || path.endsWith("Desktop") || path.endsWith("Documents") || path.endsWith("Downloads")) return { ...base, image: ICONS.dir, real: false };
    return { ...base, image: ICONS["." + ext] || ICONS[".txt"], real: false };
  }
  let savedHome = null;
  const PALETTE = ["#f08a4b", "#4fb3ff", "#3fc9a3", "#b58cff", "#f2c94c", "#ff7a90", "#8fd14f", "#5ad1e0"];
  function homeView() {
    const U = "C:\\Users\\camille";
    const cfg = savedHome || {
      places: [["Bureau", "Desktop"], ["Documents", "Documents"], ["Téléchargements", "Downloads"], ["Images", "Pictures"], ["Vidéos", "Videos"], ["Musique", "Music"]].map(([l, d]) => ({ path: `${U}\\${d}`, label: l, color: null })),
      courses: ["S5 Thermodynamique", "S5 Électronique numérique", "S5 Mécanique des fluides", "S6 Automatique", "Anglais", "Stage"].map((n) => ({ path: `${ROOT()}\\${n}`, label: null, color: null })),
      coursesTitle: "Mes cours",
    };
    const item = (it, i, colored) => ({ path: it.path, name: it.label || it.path.split("\\").pop(), label: it.label, color: it.color || (colored ? PALETTE[i % 8] : ""), customColor: !!it.color, exists: true });
    return { places: cfg.places.map((p, i) => item(p, i, false)), courses: cfg.courses.map((c, i) => item(c, i, true)), coursesTitle: cfg.coursesTitle, drives: commands.explorer_places().drives, customized: !!savedHome, palette: PALETTE, downloads: DL, showDownloads: cfg.downloads ?? true };
  }

  const commands = {
    "plugin:event|listen": (a) => { (handlers[a.event] ||= []).push(a.handler); return a.handler; },
    "plugin:event|unlisten": () => null,
    status: () => status,
    explorer_target: () => null,
    explorer_places: () => ({
      places: [
        ...(phase === "noFolder" ? [] : [{ kind: "indexed", name: "Cours", path: ROOT(), free: null, total: null }]),
        { kind: "home", name: "camille", path: "C:\\Users\\camille", free: null, total: null },
        { kind: "desktop", name: "Bureau", path: "C:\\Users\\camille\\Desktop", free: null, total: null },
        { kind: "documents", name: "Documents", path: "C:\\Users\\camille\\Documents", free: null, total: null },
        { kind: "downloads", name: "Téléchargements", path: "C:\\Users\\camille\\Downloads", free: null, total: null },
      ],
      drives: [
        { kind: "drive", name: "Windows (C:)", path: "C:\\", free: 41e9, total: 255e9 },
        { kind: "drive", name: "Données (D:)", path: "D:\\", free: 610e9, total: 931e9 },
        { kind: "drive", name: "USB (E:)", path: "E:\\", free: 2e9, total: 31e9 },
      ],
    }),
    explorer_list: (a) => listing(a.path),
    explorer_peek: (a) => listing(a.path),
    // Après le jalon 22 : un téléchargement de Norl en cours (nom final), un en pause, un qui attend « Garder ».
    // Jalon 23 : contenu identique (inventé) : deux copies du sujet, une de Mesures.
    downloads_duplicates: () => ({
      groups: [
        { keep: DL + "\sujet_projet.pdf", copies: [DL + "\sujet_projet (1).pdf", DL + "\TP5_enonce.pdf"], size: 2_663_000 },
        { keep: DL + "\Mesures.xlsx", copies: [DL + "\Mesures (1).xlsx"], size: 22_000 },
      ],
      partial: false,
    }),
    downloads_progress: () => [
      { path: DL + "\\slides_cours7.pptx", filename: "slides_cours7.pptx", received: 1_300_000, total: 4_000_000, speed: 600_000, state: "progressing", startTime: Date.now() - 4000, awaiting: false },
      { path: DL + "\\photo_tableau.png", filename: "photo_tableau.png", received: 900_000, total: 2_100_000, speed: 0, state: "paused", startTime: Date.now() - 9000, awaiting: false },
      { path: "C:\\Users\\camille\\AppData\\Roaming\\Norl\\downloads-pending\\setup-outil.exe", filename: "setup-outil.exe", received: 54_000_000, total: 54_000_000, speed: 0, state: "progressing", startTime: Date.now() - 20000, awaiting: true },
    ],
    explorer_subdirs: (a) => {
      const p = a.path.replace(/\\$/, "");
      const names = p === "C:" ? ["Program Files", "Users", "Windows"] : p.endsWith("Users") ? ["camille", "Public"] : p.endsWith("camille") ? ["Desktop", "Documents", "Downloads", "Pictures"] : p.endsWith("Documents") ? ["Cours", "Administratif"] : p.endsWith("Cours") ? ["S5 Thermodynamique", "S5 Électronique numérique", "S5 Mécanique des fluides", "S6 Automatique", "Anglais", "Stage"] : p.endsWith("Thermodynamique") ? ["CM", "TD", "TP", "Annales"] : [];
      return names.map((nm) => ({ name: nm, path: (p.length === 2 ? p + "\\" : p + "\\") + nm }));
    },
    explorer_icons: (a) => a.keys.map((k) => ({ key: k, image: ICONS[k] || ICONS[".txt"], typeName: TYPES[k] || null })),
    explorer_preview: (a) => {
      const e = thermo.find((x) => x.path === a.path);
      if (e && e.dir) return { seq: a.seq, path: a.path, kind: "folder", text: null, truncated: false, units: null, unitCount: 0, image: null, children: 12, note: null };
      return { seq: a.seq, path: a.path, kind: "text", text: "Le premier principe de la thermodynamique exprime la conservation de l'énergie : pour un système fermé, la variation d'énergie interne ΔU est égale à la somme du travail W et de la chaleur Q échangés avec le milieu extérieur.\n\nΔU = W + Q\n\n1.1 Système, état, transformation\nOn appelle système la portion de l'univers que l'on étudie. Un système est dit fermé s'il n'échange pas de matière avec l'extérieur, isolé s'il n'échange ni matière ni énergie.\n\n1.2 Travail des forces de pression\nPour une transformation quasi statique, δW = −P dV. Le travail reçu par le gaz lors d'une compression est positif.", truncated: true, units: "pages", unitCount: 34, image: null, children: null, note: null };
    },
    explorer_search: () => ({
      seq: 1, total: 23, corrections: [], onlyStopwords: false, micros: 2300, error: null, scope: ROOT() + "\\S5 Thermodynamique", namesTotal: 2, namesPartial: false,
      names: [hit(901, "Chapitre 3 - Machines thermiques, cycles de Carnot, Rankine et Brayton (version corrigée).pdf", "S5 Thermodynamique", null, null, null), hit(902, "Carnot - exercices.docx", "S5 Thermodynamique\\TD", null, null, null)],
      hits: [
        hit(1, "Chapitre 3 - Machines thermiques, cycles de Carnot, Rankine et Brayton (version corrigée).pdf", "S5 Thermodynamique", "page 12", 12, null),
        hit(2, "Fiche de révision.md", "S5 Thermodynamique", "ligne 48", null, 48),
        hit(3, "TD4 - cycles.pdf", "S5 Thermodynamique\\TD", "page 2", 2, null),
        hit(4, "Formulaire partiel.docx", "S5 Thermodynamique", null, null, null),
      ],
    }),
    explorer_snippets: (a) => a.docs.map((d) => ({ doc: d, cutBefore: true, cutAfter: true, note: null, fragments: [{ text: "le rendement maximal d'un moteur ditherme est celui du ", hl: false }, { text: "cycle de Carnot", hl: true }, { text: ", formé de deux isothermes et de deux adiabatiques réversibles : η = 1 − Tf/Tc. Aucun ", hl: false }, { text: "cycle", hl: true }, { text: " réel ne peut l'atteindre.", hl: false }] })),
    search: () => ({ seq: 1, total: 23, namesTotal: 3, namesPartial: false, names: [dirHit("Carnot", "S5 Thermodynamique\\TD"), { ...hit(4294967295, "Carnot - schéma.png", "S5 Thermodynamique", null, null, null), ext: "png" }, hit(4294967295, "Carnot - exercices.xlsx", "S5 Thermodynamique\\TD", null, null, null)], corrections: [{ word: "carnott", suggestions: ["carnot"] }], onlyStopwords: false, micros: 1800, error: null, hits: [hit(1, "Chapitre 3 - Machines thermiques.pdf", "S5 Thermodynamique", "page 12", 12, null), hit(2, "Fiche de révision.md", "S5 Thermodynamique", "ligne 48", null, 48), hit(3, "TD4 - cycles.pdf", "S5 Thermodynamique\\TD", "page 2", 2, null), hit(4, "calcul_rendement.py", "S5 Thermodynamique", "ligne 12", null, 12)] }),
    snippets: (a) => commands.explorer_snippets(a),
    get_settings: () => ({ settings: { roots: phase === "noFolder" ? [] : [ROOT(), "D:\\Projets"], ocr: false, tesseract: null, excludes: ["*.tmp", "brouillons"], shortcut: "Alt+Shift+Space", autostart: false, previews: { thumbnails: q.get("nothumbs") ? false : true, full: true }, restoreTabs: q.get("start") !== "home" }, indexDir: "C:\\Users\\camille\\AppData\\Local\\IndexFiles\\index", settingsPath: "C:\\Users\\camille\\AppData\\Local\\IndexFiles\\settings.json", shortcutError: null, tesseract: "D:\\Programs\\Tesseract-OCR\\tesseract.exe", warning: null, version: "0.1.0 · a1b2c3d du 2026-12-09" }),
    // --- Jalon 14 : vignettes, pages de PDF, accueil (images factices en SVG)
    explorer_thumbnails: (a) => a.paths.map((p) => fakeThumb(p, a.size)),
    explorer_pdf_page: (a) => ({ path: a.path, page: a.page, pageCount: 34, image: pageSvg(a.page + 1, false), width: 600, height: 848 }),
    thumbs_cache_info: () => [412, 23_800_000],
    thumbs_cache_clear: () => [0, 0],
    // Jalon 16.
    perf_mode: () => ({ trace: false, scroll: false }),
    perf_log: () => null,
    media_url: () => null,
    take_search: () => null,
    open_web: () => null,
    web_info: (a) => ({ norl: true, opens: /.(html?|url)$/i.test(a.path), origin: /.pdf$/i.test(a.path) ? { host: "moodle.exemple.fr", pageUrl: "https://moodle.exemple.fr/cours", fileUrl: null } : null }),
    explorer_document: (a) => ({ path: a.path, kind: /.pptx$/i.test(a.path) ? "slides" : /.xlsx$/i.test(a.path) ? "sheets" : "word", skippedImages: 0, truncated: false, sections: [{ title: "Séance 1 — Intégrales", blocks: [{ type: "heading", level: 1, runs: [{ text: "Intégrales de Riemann", bold: false, italic: false, underline: false }] }, { type: "paragraph", bullet: null, runs: [{ text: "Une fonction ", bold: false, italic: false, underline: false }, { text: "continue", bold: true, italic: false, underline: false }, { text: " sur [a, b] est intégrable.", bold: false, italic: false, underline: false }] }, { type: "paragraph", bullet: 0, runs: [{ text: "linéarité", bold: false, italic: false, underline: false }] }, { type: "paragraph", bullet: 0, runs: [{ text: "relation de Chasles", bold: false, italic: true, underline: false }] }, { type: "table", rows: [["f(x)", "Primitive"], ["x^n", "x^(n+1)/(n+1)"], ["1/x", "ln|x|"]] }] }] }),
    home_get: () => homeView(),
    // Jalon 25 : `favs=0` sans favoris ; sinon quatre, dont un dossier absent si `favs=absent`.
    favorites_get: () => favView(),
    favorites_save: (a) => { favPaths = a.paths; return favView(); },
    home_save: (a) => { savedHome = a.config; return homeView(); },
    home_reset: () => { savedHome = null; return homeView(); },
    home_card: (a) => ({ path: a.path, files: 12 + (a.path.length % 30), truncated: false, error: null, recent: ["Chapitre 3 - Cycles.pdf", "Fiche de révision.md", "TD4.pdf", "Projet.pptx"].slice(0, a.recent).map((n, i) => ({ path: a.path + "\\" + n, name: n, ext: n.split(".").pop(), modified: now - (i + (a.path.length % 5)) * day })) }),
    explorer_rename: (a) => a.path,
    explorer_new_folder: (a) => a.dir + "\\Nouveau dossier",
    // Jalon 18 : un faux presse-papiers de Windows (jamais le vrai).
    explorer_clipboard_state: () => ({ seq: fakeClip.seq, hasFiles: fakeClip.paths.length > 0, paths: [], mode: fakeClip.mode }),
    explorer_clipboard_read: () => ({ seq: fakeClip.seq, hasFiles: fakeClip.paths.length > 0, paths: fakeClip.paths, mode: fakeClip.mode }),
    explorer_clipboard_write: (a) => { fakeClip = { seq: fakeClip.seq + 1, paths: a.paths, mode: a.mode }; return fakeClip.seq; },
    explorer_clipboard_clear: (a) => { if (a.seq !== fakeClip.seq) return false; fakeClip = { seq: fakeClip.seq + 1, paths: [], mode: "copy" }; return true; },
    explorer_transfer: () => 1,
    // Jalon 18 : la Corbeille (scènes `bin`, `binRestore`, `binEmpty`, avec start=home).
    recycle_bin_list: () => binView(),
    recycle_bin_restore: (a) => {
      const out = a.ids.map((id, i) => {
        const it = binItems.find((x) => x.id === id);
        if (i === 1) return { id, name: it.name, target: null, renamed: false, recreated: false, error: "accès refusé : rien n'a été déplacé" };
        const renamed = i === 0;
        const name = renamed ? it.name.replace(/(\.[^.]+)?$/, " (2)$1") : it.name;
        return { id, name: it.name, target: it.folder + "\\" + name, renamed, recreated: i === 2, error: null };
      });
      binItems = binItems.filter((x) => !out.some((r) => r.id === x.id && !r.error));
      return out;
    },
    explorer_recycle_bin: () => null,
  };
  let binItems = scene === "binEmpty" ? [] : [
    ["Chapitre 3 - Cycles.pdf", ROOT() + "\\S5 Thermodynamique", 2_400_000, 0.02],
    ["TD4 corrigé.docx", ROOT() + "\\S5 Thermodynamique\\TD", 81_000, 0.3],
    ["Brouillon", ROOT() + "\\S5 Mécanique des fluides\\Projet", 14_200_000, 1.2],
    ["notes-amphi.md", "C:\\Users\\camille\\Desktop", 3_100, 2.5],
    ["capture 2026-11-02.png", "C:\\Users\\camille\\Pictures\\Captures d'écran", 640_000, 9],
    ["mesures banc 2.xlsx", "D:\\Projets\\robot-suiveur\\Données", 1_250_000, 21],
    ["ancien rapport.pdf", "D:\\Projets\\robot-suiveur", 5_800_000, 60],
  ].map(([name, folder, size, ago], i) => ({ id: `C:\\$Recycle.Bin\\S-1-5-21-0-0-0-1001\\$I${i}AB${i}C`, name, folder, original: folder + "\\" + name, deleted: now - ago * day, size, dir: !name.includes("."), ext: name.includes(".") ? name.split(".").pop() : "", icon: name.includes(".") ? "." + name.split(".").pop() : "dir" }));
  function binView() { return { items: binItems, drives: ["C:", "D:"], problems: [] }; }
  let fakeClip = { seq: 1, paths: [], mode: "copy" };

  // Jalon 16 : une diapositive chargée (20 puces) doit s'allonger, pas être coupée.
  const baseDocument = commands.explorer_document;
  commands.explorer_document = (a) => {
    const d = baseDocument(a);
    if (d.kind === "slides") for (let i = 1; i <= 20; i++) d.sections[0].blocks.push({ type: "paragraph", bullet: i % 3 === 0 ? 1 : 0, runs: [{ text: `Point ${i} : rendement du cycle et pertes`, bold: false, italic: false, underline: false }] });
    // Jalon 19 : une diapositive placée, en premier (titre au milieu, corps réduit à 90 %, image, légende centrée dessous).
    if (d.kind === "slides") {
      const r = (text, extra = {}) => ({ text, bold: false, italic: false, underline: false, size: null, ...extra });
      const p = (text, bullet, size, align = null, runs = null) => ({ type: "paragraph", bullet, align, size, runs: runs ?? [r(text)] });
      d.sections.unshift({
        title: "Cycle de Carnot",
        layout: {
          width: 960, height: 540, titleSize: 4400,
          frames: [
            { x: 687, y: 532, w: 8625, h: 1932, start: 0, end: 0, title: true, fontScale: 100000, anchor: "middle" },
            { x: 687, y: 2662, w: 5200, h: 6344, start: 0, end: 4, title: false, fontScale: 90000, anchor: "top" },
            { x: 6100, y: 2662, w: 3212, h: 3000, start: 4, end: 5, title: false, fontScale: 100000, anchor: "middle" },
            { x: 6100, y: 5800, w: 3212, h: 800, start: 5, end: 6, title: false, fontScale: 100000, anchor: "top" },
          ],
        },
        blocks: [
          p("", 0, 2800, null, [r("Deux "), r("isothermes", { bold: true }), r(" et deux adiabatiques")]),
          p("rendement maximal entre deux sources", 0, 2800),
          p("η = 1 − T_f / T_c", 1, 2400, null, [r("η = 1 − T", { italic: true }), r("f", { size: 1600 }), r(" / T"), r("c", { size: 1600 })]),
          p("réversible : aucune création d'entropie", 1, 2400),
          { type: "image", url: slideSvg },
          p("schéma du cycle (diagramme P-V)", null, 1800, "center"),
        ],
      });
      // Jalon 20 : une diapositive en couleurs, en deuxième (fond sombre, titre
      // blanc, rectangle arrondi plein avec texte blanc et un passage jaune,
      // ellipse et rectangle encadré sans texte).
      const frame = (o) => ({ title: false, fontScale: 100000, anchor: "top", fill: null, line: null, geometry: "rect", textColor: null, ...o });
      d.sections.splice(1, 0, {
        title: "Bilan énergétique",
        layout: {
          width: 960, height: 540, titleSize: 4400, background: 0x1f2a44,
          frames: [
            frame({ x: 687, y: 532, w: 8625, h: 1932, start: 0, end: 0, title: true, anchor: "middle", textColor: 0xffffff }),
            frame({ x: 687, y: 2900, w: 4600, h: 4200, start: 0, end: 3, geometry: "roundRect", fill: 0x4472c4, line: { color: 0x2f5597, width: 100 }, textColor: 0xffffff, anchor: "middle" }),
            frame({ x: 6300, y: 2900, w: 2600, h: 4622, start: 3, end: 3, geometry: "ellipse", fill: 0xed7d31 }),
            frame({ x: 6900, y: 4500, w: 1400, h: 1400, start: 3, end: 4, geometry: "rect", line: { color: 0xffffff, width: 200 }, textColor: 0xffffff, anchor: "middle" }),
          ],
        },
        blocks: [
          p("", null, 2400, "center", [r("Chaleur reçue : "), r("Q", { bold: true, color: 0xffd966 }), r("c")]),
          p("Travail fourni : W", null, 2400, "center"),
          p("Pertes : Q_f", null, 2000, "center"),
          p("η", null, 3200, "center"),
        ],
      });
      // long=N : N puces de plus dans le corps placé, qui déborde de son cadre.
      const extra = Number(q.get("long") ?? 0);
      if (extra > 0) {
        const placedSlide = d.sections[0];
        const more = Array.from({ length: extra }, (_, i) => p(`Point ${i + 1} : rendement du cycle et pertes`, i % 3 === 2 ? 1 : 0, 2400));
        placedSlide.blocks.splice(4, 0, ...more);
        placedSlide.layout.frames[1].end += extra;
        placedSlide.layout.frames[2].start += extra;
        placedSlide.layout.frames[2].end += extra;
        placedSlide.layout.frames[3].start += extra;
        placedSlide.layout.frames[3].end += extra;
      }
    }
    // Jalon 20 : des graphiques (Word : histogramme ; classeur : courbe et
    // secteurs ; diapositive : barres empilées dans un cadre).
    const tps = ["TP1", "TP2", "TP3", "TP4", "TP5"];
    const chart = (o) => ({ type: "chart", chart: { grouping: "clustered", title: null, ...o } });
    const serie = (name, values, color = null, pointColors = []) => ({ name, values, color, pointColors });
    if (d.kind === "word") {
      d.sections[0].blocks.push(chart({
        kind: "column", title: "Rendement mesuré et théorique",
        categories: tps,
        series: [serie("Mesuré", [0.31, 0.34, null, 0.38, 0.36]), serie("Carnot", [0.42, 0.42, 0.45, 0.47, 0.47])],
      }));
    }
    if (d.kind === "sheets") {
      d.sections[0].blocks.push(chart({
        kind: "line", title: "Température en sortie (°C)",
        categories: ["0 s", "10 s", "20 s", "30 s", "40 s", "50 s", "60 s"],
        series: [serie("Essai 1", [20, 34, 47, 55, 61, 64, 65]), serie("Essai 2", [20, 30, 41, 50, 57, 62, 64], 0xc00000)],
      }));
      d.sections[0].blocks.push(chart({
        kind: "doughnut", title: "Répartition du travail",
        categories: ["Cours", "TD", "TP", "Projet"],
        series: [serie("Heures", [24, 18, 12, 30], null, [null, null, 0x70ad47, null])],
      }));
    }
    if (d.kind === "slides") {
      d.sections.splice(2, 0, {
        title: "Résultats par séance",
        layout: {
          width: 960, height: 540, titleSize: 4000, background: 0xffffff,
          frames: [
            { x: 687, y: 400, w: 8625, h: 1400, start: 0, end: 0, title: true, fontScale: 100000, anchor: "middle", fill: null, line: null, geometry: "rect", textColor: 0x1f2a44 },
            { x: 687, y: 2000, w: 8625, h: 7400, start: 0, end: 1, title: false, fontScale: 100000, anchor: "top", fill: null, line: null, geometry: "rect", textColor: 0x404040 },
          ],
        },
        blocks: [chart({
          kind: "bar", grouping: "stacked", categories: tps,
          series: [serie("Préparation", [20, 25, 15, 30, 20]), serie("Mesures", [60, 50, 70, 45, 55]), serie("Rédaction", [40, 35, 30, 50, 45])],
        })],
      });
    }
    return d;
  };

  // doc=<url file:///…json> : un vrai `DocumentView` (sortie de `document::view`),
  // lu tel quel à la place du document inventé.
  const realDoc = q.get("doc");
  if (realDoc) {
    commands.explorer_document = () => {
      const x = new XMLHttpRequest();
      x.open("GET", realDoc, false);
      x.send();
      return JSON.parse(x.responseText);
    };
  }

  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: win }, currentWebview: { windowLabel: win, label: win } },
    transformCallback(cb, once) { const id = cbId++; callbacks.set(id, cb); return id; },
    unregisterCallback(id) { callbacks.delete(id); },
    async invoke(cmd, args) {
      const f = commands[cmd];
      if (!f) { console.warn("mock: commande inconnue", cmd); return null; }
      return f(args || {});
    },
    convertFileSrc: (p) => p,
    plugins: { path: { sep: "\\", delimiter: ";" } },
  };
  window.__emit = (event, payload) => (handlers[event] || []).forEach((h) => callbacks.get(h)?.({ event, id: 1, payload }));

  // Scènes : actions sur la page une fois montée.
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const $ = (s) => document.querySelector(s);
  const $$ = (s) => [...document.querySelectorAll(s)];
  async function play() {
    await wait(400);
    const rows = $$(".tile, .row[role=row]");
    const mouse = (el, type, opts = {}) => { const r = el.getBoundingClientRect(); el.dispatchEvent(new MouseEvent(type, { bubbles: true, button: opts.button || 0, ctrlKey: !!opts.ctrl, shiftKey: !!opts.shift, clientX: r.left + 40, clientY: r.top + r.height / 2 })); };
    const pickRow = (i, o) => { if (rows[i]) { mouse(rows[i], "mousedown", o); mouse(rows[i], "click", o); } };
    const key = (k, o = {}) => window.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, ...o }));
    if (scene === "list" || scene === "nopreview") { pickRow(4); await wait(300); }
    if (scene === "multi") { pickRow(4); pickRow(6, { shift: true }); pickRow(9, { ctrl: true }); }
    if (scene === "menu") { pickRow(5); await wait(50); rows[5] && mouse(rows[5], "contextmenu"); }
    if (scene === "rename") { pickRow(7); await wait(50); key("F2"); }
    if (scene === "recycle") { pickRow(4); pickRow(5, { ctrl: true }); key("Delete"); }
    if (scene === "folder") { pickRow(0); await wait(300); }
    if (scene === "failed") { pickRow(13); await wait(300); }
    if (scene === "search") {
      const input = $(".search input") || $("input.query");
      if (input) { input.value = "cycle carnot"; input.dispatchEvent(new Event("input", { bubbles: true })); }
    }
    if (scene === "transfer") {
      pickRow(4);
      window.__emit("transfer", { id: 1, mode: "copy", state: "running", dest: "D:\\Sauvegardes\\Cours", items: 14, doneBytes: 182e6, totalBytes: 410e6, doneFiles: 6, totalFiles: 14, current: "D:\\Sauvegardes\\Cours\\Présentation projet échangeur.pptx", cancelled: false, failures: [], linksSkipped: 0, unchanged: 0, targets: [] });
      window.__emit("transfer", { id: 2, mode: "move", state: "done", dest: "E:\\", items: 3, doneBytes: 3e6, totalBytes: 3e6, doneFiles: 2, totalFiles: 3, current: null, cancelled: false, failures: [{ path: "C:\\x\\Mesures TP2.xlsx", reason: "le fichier est ouvert dans un autre programme" }], linksSkipped: 0, unchanged: 0, targets: [] });
    }
    if (scene === "settings") window.__emit("shown", "settings");
    if (scene === "long") { pickRow(0); await wait(50); key("End"); }
    if (scene === "cut") { pickRow(5); key("x", { ctrlKey: true }); }
    // Jalon 14
    const button = (text) => $$("button").find((b) => b.textContent.trim().startsWith(text));
    if (scene === "homeEdit") { button("Modifier l'accueil")?.click(); await wait(100); $$(".swatch-button")[1]?.click(); }
    if (scene === "flyout") { pickRow(4); const chevrons = $$(".steps .chevron"); chevrons[q.get("step") ? Number(q.get("step")) : 3]?.click(); }
    if (scene === "viewer") { pickRow(Number(q.get("row") ?? 4)); await wait(50); key(" "); }
    if (scene === "many") { pickRow(0); await wait(50); for (let i = 0; i < 30; i++) key("ArrowDown"); }
    if (scene === "pick") { pickRow(Number(q.get("row") ?? 4)); }
    // Jalon 18 : la Corbeille, ouverte depuis l'accueil.
    if (scene.startsWith("bin")) {
      $(".drive.bin")?.click();
      await wait(200);
      const binRows = $$(".bin-view .row[role=row]");
      const pickBin = (i, o) => binRows[i] && mouse(binRows[i], "mousedown", o);
      pickBin(0); pickBin(1, { ctrl: true }); pickBin(2, { ctrl: true });
      if (scene === "binRestore") { await wait(50); button("Restaurer")?.click(); }
    }
  }
  addEventListener("load", () => void play());
})();
