// Local conversion only. Use text and XML data, never execute embedded content.
import { unzipSync, strFromU8 } from "fflate";
import {localOcr,type LocalOcr} from "./ocr";
import { localTranscript } from "./mic";

export const maxTextBytes=512*1024;
const unsupported="Export a text document, PDF, EPUB, DOCX, XLSX, PPTX, ODT, ODS, ODP or CSV and try again.";
const empty="No readable text. Use OCR for scanned pages, or export a text version.";
const limit="Document too large. Split it into smaller sections.";
const utf8=new TextEncoder();
function bounded(text:string) {
  if (text.length>maxTextBytes || utf8.encode(text).length>maxTextBytes) throw Error(limit);
  if (text.includes("\0") || !text.trim()) throw Error(empty);
  return text;
}
function xml(raw:string) {
  // Reject entity declarations. A simple HTML doctype is common in EPUB.
  raw=raw.replace(/<!doctype\s+html\s*>/i,"");
  if (/<!doctype|<!entity|<\?xml-stylesheet/i.test(raw)) throw Error(unsupported);
  const doc=new DOMParser().parseFromString(raw,"application/xml");
  if(doc.querySelector("parsererror")) throw Error(unsupported);
  return doc;
}
const nodes=(root:Document|Element,tag:string)=>Array.from(root.getElementsByTagNameNS("*",tag));
const text=(node:Element,tag:string)=>nodes(node,tag).map(n=>n.textContent).join("");
async function packageText(bytes:Uint8Array,ext:string,ocr:LocalOcr) {
  let total=0,count=0;
  const entries=unzipSync(bytes,{filter:f=>{
    if(++count>3000 || /\\|(^|\/)\.\.(\/|$)|^\/|vbaproject\.bin$|\/activex\//i.test(f.name)) throw Error(unsupported);
    const picture=ext==="pptx" && /^ppt\/media\/[^/]+\.(png|jpe?g)$/i.test(f.name);
    if (!picture && !/\.(xml|rels|opf|xhtml|html|htm)$/i.test(f.name)) return false;
    total+=f.originalSize;
    if(total>32*1024*1024 || f.originalSize>12*1024*1024) throw Error(limit);
    return true;
  }});
  const read=(path:string)=>{
    if(!Object.hasOwn(entries,path)) throw Error(unsupported);
    return xml(strFromU8(entries[path]));
  };
  const relative=(file:string,path:string)=>{
    const u=new URL(path,"https://archive.invalid/"+file);
    if(u.origin!=="https://archive.invalid") throw Error(unsupported);
    return decodeURIComponent(u.pathname.slice(1));
  };
  const order=(file:string,kind:string)=>{
    const rels=read(file.replace(/([^/]+)$/,"_rels/$1.rels"));
    const refs=new Map(nodes(rels,"Relationship").map(r=>[r.getAttribute("Id"),r.getAttribute("Target")]));
    return nodes(read(file),kind).map(n=>{
      const target=refs.get(n.getAttribute("r:id"));
      if(!target) throw Error(unsupported);
      return {path:relative(file,target),name:n.getAttribute("name")};
    });
  };
  if(ext==="docx") return nodes(read("word/document.xml"),"p").map(p=>text(p,"t")).join("\n");
  if(ext==="pptx") {
    const slides:string[]=[];
    for (const {path} of order("ppt/presentation.xml","sldId")) {
      const slide=read(path);
      let content=nodes(slide,"p").map(p=>text(p,"t")).join("\n").trim();
      if (!content && nodes(slide,"blip").length) {
        const rels=read(path.replace(/([^/]+)$/,"_rels/$1.rels"));
        for (const pic of nodes(slide,"blip")) {
          const ref=nodes(rels,"Relationship").find(r=>r.getAttribute("Id")===pic.getAttribute("r:embed"));
          if (!ref || ref.getAttribute("TargetMode")==="External") continue;
          const file=relative(path,ref.getAttribute("Target")||"");
          const image=entries[file];
          if (image && /\.(png|jpe?g)$/i.test(file)) {
            const words=await ocr.read(new Blob([new Uint8Array(image)],{type:/png$/i.test(file)?"image/png":"image/jpeg"}));
            if(words) content+="\n[OCR] "+words;
          }
        }
      }
      slides.push(content.trim());
    }
    if (!slides.some(Boolean)) throw Error(empty);
    return slides.map((s,i)=>"Slide "+(i+1)+"\n"+(s||"[No readable text]")).join("\n\n");
  }
  if(ext==="xlsx") {
    const shared=entries["xl/sharedStrings.xml"] ? nodes(read("xl/sharedStrings.xml"),"si").map(n=>text(n,"t")) : [];
    let size=0;
    return order("xl/workbook.xml","sheet").map(({path,name})=>{
      const rows=nodes(read(path),"row").map(row=>nodes(row,"c").map(c=>{
        const type=c.getAttribute("t"), v=text(c,"v");
        const value=type==="s"?shared[Number(v)]:type==="inlineStr"?text(c,"t"):v || text(c,"f");
        const cell=(c.getAttribute("r")||"")+" "+(value??"");
        if((size+=cell.length)>maxTextBytes) throw Error(limit);
        return cell;
      }).join("\t"));
      return name+"\n"+rows.join("\n");
    }).join("\n\n");
  }
  if(ext==="epub") {
    const file=nodes(read("META-INF/container.xml"),"rootfile")[0]?.getAttribute("full-path");
    if(!file) throw Error(unsupported);
    const book=read(file);
    const items=new Map(nodes(book,"item").map(n=>[n.getAttribute("id"),n.getAttribute("href")]));
    const seen=new Set<string>();
    return nodes(book,"itemref").map(n=>{
      const href=items.get(n.getAttribute("idref"));
      if(!href) throw Error(unsupported);
      const path=relative(file,href);
      if(seen.has(path)) return "";
      seen.add(path);
      const doc=read(path);
      for(const node of doc.querySelectorAll("script,style,head,svg,iframe,object")) node.remove();
      for(const n of doc.querySelectorAll("p,li,br,h1,h2,h3,h4,h5,h6,div")) n.after("\n");
      return doc.documentElement.textContent?.trim();
    }).join("\n\n");
  }
  const doc=read("content.xml");
  if(ext==="ods") return nodes(doc,"table").map(t=>[t.getAttribute("table:name"),
    ...nodes(t,"table-row").map(row=>nodes(row,"table-cell").map(c=>c.textContent).join("\t"))].join("\n")).join("\n\n");
  return Array.from(doc.getElementsByTagName("*")).filter(n=>["p","h"].includes(n.localName)).map(n=>n.textContent).join("\n");
}

async function pdfText(data:Uint8Array,ocr:LocalOcr) {
  const pdf=await import("pdfjs-dist");
  pdf.GlobalWorkerOptions.workerSrc=(await import("pdfjs-dist/build/pdf.worker.min.mjs?url")).default;
  const job=pdf.getDocument({data,isEvalSupported:false,useWorkerFetch:false,useWasm:false,disableFontFace:true,stopAtErrors:true});
  try {
    const book=await job.promise;
    if(book.numPages>400) throw Error(limit);
    const pages:string[]=[];
    let length=0;
    for(let i=1;i<=book.numPages;i++) {
      const page=await book.getPage(i);
      const words=await page.getTextContent();
      let content=words.items.map(item=>"str" in item?item.str+(item.hasEOL?"\n":""):"").join("").trim();
      if (!content) {
        const raw=page.getViewport({scale:1});
        const viewport=page.getViewport({scale:Math.min(3,2400/Math.max(raw.width,raw.height))});
        const canvas=document.createElement("canvas");
        canvas.width=Math.ceil(viewport.width); canvas.height=Math.ceil(viewport.height);
        await page.render({canvas,viewport}).promise;
        const recognized=await ocr.read(canvas);
        if(recognized) content="[OCR] "+recognized;
      }
      page.cleanup();
      if((length+=content.length)>maxTextBytes) throw Error(limit);
      if(content) pages.push("Page "+i+"\n"+content);
    }
    return pages.join("\n\n");
  } finally { await job.destroy(); }
}

async function recording(file:File, current:()=>boolean) {
  const url=URL.createObjectURL(file);
  const media=document.createElement("video");
  try {
    media.preload="metadata";
    await new Promise<void>((ok,fail)=>{
      const timer=setTimeout(()=>fail(Error("Unable to open recording.")),12000);
      media.onloadedmetadata=()=>{clearTimeout(timer);ok();};
      media.onerror=()=>{clearTimeout(timer);fail(Error("Unsupported recording. Export WAV or use Files to inspect the clip."));};
      media.src=url;
    });
    if(!Number.isFinite(media.duration)||media.duration<=0||media.duration>300) throw Error("For long recordings, use Files to select a shorter clip.");
    const context=new OfflineAudioContext(1,Math.ceil(media.duration*16000),16000);
    const audio=await context.decodeAudioData(await file.arrayBuffer());
    if(audio.duration>301) throw Error("Select a shorter clip.");
    const source=context.createBufferSource();
    source.buffer=audio;source.connect(context.destination);source.start();
    const samples=(await context.startRendering()).getChannelData(0);
    const parts=[];
    for(let offset=0;offset<samples.length;offset+=25*16000) {
      if(!current()) throw Error("Chat changed. Select the recording again.");
      const pcm=Int16Array.from(samples.subarray(offset,offset+25*16000),s=>Math.max(-32768,Math.min(32767,Math.round(s*32767))));
      const words=await localTranscript([pcm],"whisper");
      if(words) parts.push("["+offset/16000+"s] "+words);
    }
    if(!parts.length) throw Error("No speech was recognized. Check local Whisper in Voice settings.");
    return parts.join("\n");
  } finally { media.removeAttribute("src"); media.load(); URL.revokeObjectURL(url); }
}

export const isRecording=(name:string)=>/\.(wav|mp3|m4a|flac|ogg|mp4|mov|webm|mkv)$/i.test(name);
export async function readDocument(file:File,current:()=>boolean) {
  const ext=file.name.toLowerCase().split(".").pop()!;
  if(file.size>32*1024*1024) throw Error("Choose a file under 32 MiB, or select a clip in Files.");
  if(isRecording(file.name)) return bounded(await recording(file,current));
  if(/^(gdoc|gsheet|gslides|gdraw|gform)$/.test(ext)) throw Error("This is a Google Drive shortcut. Open the document and use File → Download to export a copy.");
  if(/^(txt|log|md|markdown|html?|csv|tsv|json|jsonl|xml|yaml|yml|toml|css|js|jsx|ts|tsx|py|rs|sql|srt|vtt|tex|c|cpp|java|go|sh|diff)$/.test(ext)){
    if(file.size>maxTextBytes) throw Error(limit);
    return bounded(new TextDecoder("utf-8",{fatal:true}).decode(await file.arrayBuffer()));
  }
  const data=new Uint8Array(await file.arrayBuffer());
  const ocr=localOcr(current);
  try {
  if(ext==="pdf") return bounded(await pdfText(data,ocr));
  if(/^(docx|pptx|xlsx|epub|odp|ods|odt)$/.test(ext)) return bounded(await packageText(data,ext,ocr));
  throw Error(unsupported);
  } finally { await ocr.close(); }
}
