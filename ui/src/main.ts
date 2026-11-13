import { createApp } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App.vue";
import ExplorerApp from "./explorer/ExplorerApp.vue";
import "./style.css";

// Une seule page pour les deux fenêtres : l'étiquette de la fenêtre (lue sans
// appel au Rust) choisit l'interface. « explorer » : l'explorateur du jalon 10.
const label = getCurrentWindow().label;
createApp(label === "explorer" ? ExplorerApp : App).mount("#app");
