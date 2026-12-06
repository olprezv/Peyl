#!/bin/sh
# Fabrique les images du README (docs/readme/), hors écran : Chrome headless
# dessine dans des fichiers, l'écran n'est jamais capturé. Données inventées
# (tools/apercu-ui/mock.js), jamais de vrais fichiers.
#
#   (cd ui && npm run build) && tools/readme/fabriquer.sh
set -e
ICI=$(cd "$(dirname "$0")" && pwd)
RACINE=$(cd "$ICI/../.." && pwd)
RENDRE="$RACINE/tools/apercu-ui/rendre.sh"
RENDUS="$RACINE/target/apercu-ui"
TRAVAIL="$RACINE/target/readme"
SORTIE="$RACINE/docs/readme"
CHROME=${CHROME:-"/c/Program Files/Google/Chrome/Application/chrome.exe"}
rm -rf "$TRAVAIL"; mkdir -p "$TRAVAIL" "$SORTIE"

# 1. Les scènes de l'interface.
"$RENDRE" readme-accueil   "win=explorer&start=home"                   1400 860 1 dark
"$RENDRE" readme-grille    "win=explorer&scene=pick&view=large"        1400 860 1 dark
"$RENDRE" readme-clair     "win=explorer&scene=pick&view=large"        1400 860 1 light
"$RENDRE" readme-apercu    "win=explorer&scene=viewer&row=9"           1400 860 1 dark
"$RENDRE" readme-recherche "win=main&scene=search"                     760 520 1 dark
"$RENDRE" readme-pardate   "win=explorer&dl=1&dlview=date"             1400 860 1 dark

# 2. Les compositions (bandeau, clair et sombre).
cp "$ICI/bandeau.html" "$ICI/clair-sombre.html" "$TRAVAIL/"
cp "$RACINE/crates/app/icons/source.svg" "$TRAVAIL/logo.svg"
cp "$RENDUS/readme-grille.png" "$TRAVAIL/explorateur.png"
cp "$RENDUS/readme-recherche.png" "$TRAVAIL/recherche.png"
cp "$RENDUS/readme-clair.png" "$TRAVAIL/clair.png"
cp "$RENDUS/readme-grille.png" "$TRAVAIL/sombre.png"
composer() { # <page> <image> <largeur> <hauteur>
  "$CHROME" --headless=new --disable-gpu --no-first-run --no-default-browser-check \
    --user-data-dir="$(cygpath -w "$TRAVAIL/profil-chrome")" --allow-file-access-from-files \
    --disable-background-networking --disable-component-update --hide-scrollbars \
    --window-size="$3,$4" --force-device-scale-factor=1 --virtual-time-budget=2000 \
    --screenshot="$(cygpath -w "$TRAVAIL/$2")" "file:///$(cygpath -m "$TRAVAIL/$1")" >/dev/null 2>&1
}
composer bandeau.html bandeau.png 1760 840
composer clair-sombre.html clair-sombre.png 1400 860
cp "$RENDUS/readme-accueil.png"   "$TRAVAIL/accueil.png"
cp "$RENDUS/readme-apercu.png"    "$TRAVAIL/apercu.png"
cp "$RENDUS/readme-recherche.png" "$TRAVAIL/recherche.png"
cp "$RENDUS/readme-pardate.png"   "$TRAVAIL/par-date.png"

# 3. En JPEG (qualité 88) pour alléger le dépôt ; l'icône reste en PNG.
for nom in bandeau clair-sombre accueil apercu recherche par-date; do
  powershell.exe -NoProfile -Command "
    Add-Type -AssemblyName System.Drawing
    \$img = [System.Drawing.Image]::FromFile('$(cygpath -w "$TRAVAIL/$nom.png")')
    \$codec = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object { \$_.MimeType -eq 'image/jpeg' }
    \$p = New-Object System.Drawing.Imaging.EncoderParameters 1
    \$p.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality), 88L
    \$img.Save('$(cygpath -w "$SORTIE/$nom.jpg")', \$codec, \$p); \$img.Dispose()"
done
cp "$RACINE/crates/app/icons/128x128@2x.png" "$SORTIE/icone.png"
ls -la "$SORTIE"
