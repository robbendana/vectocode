import { readFileSync } from "node:fs";
import { defineConfig } from "vite";

// The Rust engine serves the built files and the API on the same origin.
// During `npm run dev` we forward API and socket calls to the local engine.
const engine = process.env.VECTOCODE_ENGINE ?? "http://127.0.0.1:4177";

const assets:Record<string,string>={
  "worker.min.js":"node_modules/tesseract.js/dist/worker.min.js",
  "tesseract-core-lstm.wasm.js":"node_modules/tesseract.js-core/tesseract-core-lstm.wasm.js",
  ...Object.fromEntries(["eng","spa"].map(lang=>[lang+".traineddata.gz","node_modules/@tesseract.js-data/"+lang+"/4.0.0_best_int/"+lang+".traineddata.gz"])),
  "LICENSE.pdfjs":"node_modules/pdfjs-dist/LICENSE",
  "LICENSE.tesseract":"node_modules/tesseract.js/LICENSE.md",
  "LICENSE.core":"node_modules/tesseract.js-core/LICENSE",
  "LICENSE.fflate":"node_modules/fflate/LICENSE"
};
export default defineConfig({
  base: "./",
  plugins: [{
    name: "local-reading-assets",
    buildStart() {
      if (this.meta.watchMode) return;
      for (const [name,path] of Object.entries(assets)) {
        this.emitFile({type:"asset",fileName:"assets/ocr/"+name,source:readFileSync(path)});
      }
    },
    configureServer(server) {
      server.middlewares.use("/assets/ocr", (req,res,next)=>{
        const name=req.url?.slice(1) || "";
        if (!Object.hasOwn(assets,name)) return next();
        res.setHeader("Content-Type",name.endsWith(".js")?"text/javascript":"application/octet-stream");
        res.end(readFileSync(assets[name]));
      });
    },
  }],
  build: { outDir: "dist", emptyOutDir: true, target: "es2022", sourcemap: false },
  server: {
    port: 5173,
    proxy: {
      "/api": engine,
      "/ws": { target: engine.replace(/^http/, "ws"), ws: true },
    },
  },
});
