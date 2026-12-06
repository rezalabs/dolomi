import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vitest/config';

// Vitest runs the browser-facing modules through the Svelte compiler in a DOM
// environment. The production build keeps its own configuration in
// vite.config.ts and does not depend on the test runner.
export default defineConfig({
  plugins: [svelte()],
  test: {
    environment: 'jsdom',
    include: ['src/**/*.{test,spec}.{ts,js}'],
    // Vitest replaces every CSS import with an empty string. The palette test
    // reads the theme tokens from the stylesheet source, so that one raw import
    // is let through.
    css: { include: [/app\.css\?raw$/] },
    restoreMocks: true,
    unstubGlobals: true,
  },
});
