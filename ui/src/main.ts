// Before anything loads, so a light system never sees a dark flash.
document.documentElement.dataset.theme = matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';

import { mount } from 'svelte';
import App from './App.svelte';
import '@fontsource-variable/rubik';
import './app.css';
import { start } from './lib/store.svelte';

await start();
mount(App, { target: document.getElementById('app')! });
