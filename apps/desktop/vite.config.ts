import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: '127.0.0.1',
    // Tauri rebuilds its Rust target dir while Vite watches; ignoring it
    // avoids Windows EBUSY locks on build_script_build.exe during `pnpm tauri dev`.
    watch: { ignored: ['**/src-tauri/**'] },
  },
  resolve: {
    conditions: ['browser'],
  },
  test: {
    environment: 'jsdom',
    setupFiles: ['./src/test/setup.ts'],
    include: ['src/**/*.test.ts'],
    css: false,
  },
});
