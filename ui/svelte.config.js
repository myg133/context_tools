import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

export default {
  // Tells Svelte to use Vite's preprocessing pipeline.
  preprocess: vitePreprocess(),
  compilerOptions: {
    // Svelte 5 runes mode — opt-in per-component with `<svelte:options runes={true} />`.
  },
};