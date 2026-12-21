import { defineConfig } from "vite";

// `npm run dev` proxies the API to a running station (`messbar serve`).
export default defineConfig({
  server: {
    proxy: {
      "/api": { target: "http://127.0.0.1:8080", ws: true },
    },
  },
  build: { target: "es2022" },
});
