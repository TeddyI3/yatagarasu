import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

// letto sia da Vite sia da svelte-check
export default {
  preprocess: vitePreprocess(),
};
