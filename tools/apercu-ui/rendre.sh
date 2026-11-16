#!/bin/sh
# Rend l'interface construite (ui/dist) hors écran, avec Chrome headless et un
# faux pont Tauri (mock.js, données inventées). Aucune fenêtre ne s'ouvre et
# l'écran n'est jamais capturé : Chrome dessine dans un fichier PNG.
#
#   tools/apercu-ui/rendre.sh <nom> "<paramètres>" [largeur] [hauteur] [échelle] [light|dark]
#   ex. : tools/apercu-ui/rendre.sh liste "win=explorer&scene=list&tabs=1" 1120 720 1 dark
#
# Scènes (scene=) : list, multi, menu, rename, recycle, folder, failed, search,
# transfer, cut, empty, nopreview, settings (win=main). viewer (row=N ; long=N :
# diapo placée qui déborde ; doc=file:///…json : un vrai DocumentView). phase= : watching,
# indexing, noFolder, readOnly, error. Images dans target/apercu-ui/.
# Après `npm run build` (depuis ui/). Jamais de vraies données ici.
set -e
ICI=$(cd "$(dirname "$0")" && pwd)
RACINE=$(cd "$ICI/../.." && pwd)
SITE="$RACINE/target/apercu-ui/site"; OUT="$RACINE/target/apercu-ui"
CHROME=${CHROME:-"/c/Program Files/Google/Chrome/Application/chrome.exe"}
rm -rf "$SITE"; mkdir -p "$OUT"; cp -r "$RACINE/ui/dist" "$SITE"; cp "$ICI/mock.js" "$SITE/mock.js"
# La CSP de l'application (tauri.conf.json), pour qu'une violation se voie ici aussi.
CSP="default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; object-src 'none'"
perl -0pi -e "s|<head>|<head>\n<meta http-equiv=\"Content-Security-Policy\" content=\"$CSP\">\n<script src=\"./mock.js\"></script>|" "$SITE/index.html"
W=${3:-1120}; H=${4:-720}; SC=${5:-1}
SCHEME=0; [ "$6" = "light" ] && SCHEME=1
URL="file:///$(cygpath -m "$SITE")/index.html?$2"
# Profil à part : sinon Chrome peut confier la page à une fenêtre déjà ouverte.
"$CHROME" --headless=new --disable-gpu --no-first-run --no-default-browser-check \
  --user-data-dir="$(cygpath -w "$OUT/profil-chrome")" --allow-file-access-from-files \
  --disable-background-networking --disable-component-update \
  --window-size="$W,$H" --force-device-scale-factor="$SC" --blink-settings=preferredColorScheme=$SCHEME \
  --virtual-time-budget=4000 --screenshot="$(cygpath -w "$OUT/$1.png")" "$URL" >/dev/null 2>&1
echo "$OUT/$1.png"
