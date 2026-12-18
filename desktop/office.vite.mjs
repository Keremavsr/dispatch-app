// The office on its own, for the native window: npx vite build --config office.vite.mjs  ->  dist-office/
import { cpSync, copyFileSync } from 'node:fs';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
export default defineConfig({
  plugins: [react(), { name: 'scenes', closeBundle: () => { cpSync('public/scenes', 'dist-office/scenes', { recursive: true }); copyFileSync('public/logo-dispatch.png', 'dist-office/logo-dispatch.png'); } }], // the logo on the reception desk
  base: './', publicDir: false,
  build: { outDir: 'dist-office', emptyOutDir: true, chunkSizeWarningLimit: 2000, rollupOptions: { input: 'office.html' } },
});
