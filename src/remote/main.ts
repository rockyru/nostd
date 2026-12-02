// Phone client for remote session control (ADR 0004), served by the Mac's
// loopback server and reached through `tailscale serve`.
import { createApp } from 'vue';
import RemoteApp from './RemoteApp.vue';
import './remote.css';

createApp(RemoteApp).mount('#app');
