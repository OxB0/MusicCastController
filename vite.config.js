import { svelte } from '@sveltejs/vite-plugin-svelte';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vite';

const page = (name) => fileURLToPath(new URL(`ui/${name}.html`, import.meta.url));

export default defineConfig({
  root: 'ui',
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 5183, strictPort: true, host: process.env.TAURI_DEV_HOST || 'localhost' },
  build: { outDir: '../dist', emptyOutDir: true, assetsInlineLimit: 0, target: ['chrome107', 'safari16'], rollupOptions: { input: { index: page('index'), volume: page('volume') } } },
});
