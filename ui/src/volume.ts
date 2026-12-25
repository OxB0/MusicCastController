import { mount } from 'svelte';
import VolumePopup from './parts/VolumePopup.svelte';
import '@fontsource-variable/rubik';
import './app.css';
import { start } from './lib/store.svelte';

await start();
mount(VolumePopup, { target: document.getElementById('app')! });
