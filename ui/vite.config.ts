import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

// Pas de serveur de développement (`vite` / `devUrl`) : ce serait un port
// ouvert sur la machine. `npm run build` produit dist/, que Tauri embarque et
// sert par son protocole interne, en développement comme en version publiée.
export default defineConfig({
  plugins: [vue()],
  base: "./",
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    // Pas de `eval` ni de modulepreload injecté en ligne : compatible avec la
    // CSP stricte de tauri.conf.json (script-src 'self').
    modulePreload: false,
    sourcemap: false,
  },
});
