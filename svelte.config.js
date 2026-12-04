import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

// read by both Vite and svelte-check
export default {
  preprocess: vitePreprocess(),
};
