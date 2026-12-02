import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  resolve: {
    alias: {
      // The chat engine, a git submodule (`git submodule update --init`). Imported as `$ai-chat/<name>.ts`; a path
      // starting with `/` is resolved from this folder (the project root).
      '$ai-chat': '/vendor/beckwell-ai-chat/src',
    },
  },
  build: {
    rollupOptions: {
      // The launcher window, the settings window and the chat window are separate pages.
      input: { launcher: 'index.html', settings: 'settings.html', chat: 'chat.html' },
    },
  },
  test: {
    // The engine's own tests run in its repository's CI.
    include: ['src/**/*.test.ts'],
  },
  // Keep Vite from clearing the screen and hiding Rust errors.
  clearScreen: false,
  server: {
    // Same as devUrl in `tauri.conf.json`. Fail instead of moving to another port if it is taken.
    port: 1437,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
});
