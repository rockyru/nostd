import { createApp } from 'vue';
import { createPinia } from 'pinia';
import './styles/tokens.css';
import App from './App.vue';

// Native (Tauri) file drop is disabled so drop zones receive real File objects.
// Swallow drops that land outside a drop zone so the webview never navigates
// to the dropped file.
for (const type of ['dragover', 'drop'] as const) {
  window.addEventListener(type, (ev) => {
    if (!ev.dataTransfer?.types.includes('Files') || ev.defaultPrevented) return;
    ev.preventDefault();
    ev.dataTransfer.dropEffect = 'none';
  });
}

const app = createApp(App);
app.use(createPinia());
app.mount('#app');
