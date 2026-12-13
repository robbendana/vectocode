// One worker per import. All three assets are packaged with the desktop.
import type { Worker } from "tesseract.js";

export function localOcr(current:()=>boolean) {
  let worker:Worker|undefined;
  let attempts=0;
  async function read(image:HTMLCanvasElement|Blob) {
    if (!current()) throw Error("Chat changed. Select the file again.");
    if (++attempts>25) throw Error("Split scanned material into sections of up to 25 images.");
    if (!worker) {
      const {createWorker,OEM}=await import("tesseract.js");
      const root=new URL("./assets/ocr/",document.baseURI).href;
      worker=await createWorker(["eng","spa"],OEM.LSTM_ONLY,{
        workerPath:root+"worker.min.js",corePath:root+"tesseract-core-lstm.wasm.js",
        langPath:root,cacheMethod:"none",workerBlobURL:false,errorHandler:()=>{}
      });
    }
    const result=await worker.recognize(image);
    return result.data.text.trim();
  }
  return {read,close:async()=>{await worker?.terminate();}};
}
export type LocalOcr=ReturnType<typeof localOcr>;
