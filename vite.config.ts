import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  server: {
    port: 5173,
    proxy: {
      "/api/v1/sync": "http://127.0.0.1:8080",
      "/api/v1/auth": "http://127.0.0.1:8080",
      "/health": "http://127.0.0.1:8080",
    },
  },
});
