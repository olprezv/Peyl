# Icônes de l'application

Logo de Peyl (« Feuillets », variante « Nuit », choisi le 2026-12-03 sur planche :
https://claude.ai/artifact/62YbY4xdgzqBcHf4NWETkx). Deux sources, comme pour le hibou
de Norl : `crates/app/icons/source.svg` (48 px et plus) et `source-petit.svg`
(32 px et moins : carré plein cadre, deux feuilles agrandies, sans étoiles ni lueur).

Refaire les icônes (depuis `ui/`, dossier de sortie temporaire `T`) :

```
npx tauri icon ../crates/app/icons/source.svg -o T/grand -p 48,64,128,256,512
npx tauri icon ../crates/app/icons/source-petit.svg -o T/petit -p 16,20,24,32
node ../tools/icones/ico.mjs ../crates/app/icons/icon.ico T/petit/16x16.png T/petit/20x20.png T/petit/24x24.png T/petit/32x32.png T/grand/48x48.png T/grand/64x64.png T/grand/256x256.png
```

Puis copier dans `crates/app/icons` : `32x32.png` (petit), `64x64.png`, `128x128.png`,
`128x128@2x.png` (= 256), `icon.png` (= 512).
