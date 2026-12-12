import { defineConfig } from "vite";

// The Rust engine serves the built files and the API on the same origin.
// During `npm run dev` we forward API and socket calls to the local engine.
const engine = process.env.VECTOCODE_ENGINE ?? "http://127.0.0.1:4177";

export default defineConfig({
  base: "./",
  build: { outDir: "dist", emptyOutDir: true, target: "es2022", sourcemap: false },
  server: {
    port: 5173,
    proxy: {
      "/api": engine,
      "/ws": { target: engine.replace(/^http/, "ws"), ws: true },
    },
  },
});
