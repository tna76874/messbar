import { readFileSync } from "node:fs";
import { defineConfig } from "vite";

const { version } = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf8"));

// `npm run dev` proxies the API to a running station (`messbar serve`).
export default defineConfig({
  define: { __APP_VERSION__: JSON.stringify(version) },
  server: {
    proxy: {
      "/api": { target: "http://127.0.0.1:8080", ws: true },
    },
  },
  build: { target: "es2022" },
});
