import { emit, state, toast } from "./state";
import { getLang } from "./i18n";
import { esc, icon } from "./dom";
import { canvasJpeg, checkMediaTarget, mediaRoute, prepareMediaSend } from "./media-share";
import { readDocument, isRecording, maxTextBytes } from "./document-reader";
import { localOcr } from "./ocr";
import type { Message } from "./types";
import "./attachments.css";

type Chip=typeof state.chips[number];
type Snapshot={name:string;text:string};
const route=()=>JSON.stringify([state.projectId,state.worktree,state.threadId]);
const bytes=(s:string)=>new TextEncoder().encode(s).length;
const sentImages=new Map<string,Snapshot[]>();
const pending=new Set<string>();
export const converting=()=>pending.has(route());
export const documentChips=(chips:Chip[])=>chips.filter(c=>c.kind==="document").map(c=>({name:c.label,text:c.text!}));
export const pictures=(chips:Chip[])=>chips.filter(c=>c.kind==="picture");
function unique(name:string) {
  const used=new Set(state.chips.map(c=>c.label));
  const dot=name.lastIndexOf(".");
  let next=name;
  for(let n=2;used.has(next);n++) next=dot>0?name.slice(0,dot)+" "+n+name.slice(dot):name+" "+n;
  return next;
}
function add(name:string,text:string,kind="document") {
  const label=unique(name);
  if(bytes(label)>255 || /[\\/\x00-\x1f]/.test(label)) throw Error("Use a shorter file name.");
  if(kind==="document") {
    const docs=documentChips(state.chips);
    if(!text.trim() || text.includes("\0")) throw Error("No readable text.");
    if(docs.length>=8 || docs.reduce((n,d)=>n+bytes(d.text),bytes(text))>maxTextBytes)
      throw Error("Use up to eight files and 512 KiB of text. Split larger documents into sections.");
  } else if(pictures(state.chips).length>=4) throw Error("Use up to four images per message.");
  state.chips.push({kind,label,value:label,text});
  emit("composer");
}

export function pasteText(text:string) {
  if(text.length<=4000) return false;
  let count=0;
  for(const _ of text) if(++count>4000) break;
  if(count<=4000) return false;
  const ext=/^\s*(?:<!doctype\s+html\b|<(?:html|head|body|main|div|section|article|table|p|h[1-6]|ul|ol|form|header|style|script|span|a|button)\b[^>]*>)/i.test(text)?"html":
    /^(?:#{1,6} |```|~~~|>\s|\s*[-*+] \[.\] |\|.*\|\s*$)|\[[^\]\n]+\]\([^)]+\)|\*\*[^*\n]+\*\*/m.test(text)?"md":"txt";
  try { add("Pasted text."+ext,text); }
  catch(e) { toast((e as Error).message,true); }
  return true;
}

export function chooseAttachments(current:()=>boolean) {
  const input=document.createElement("input");
  input.type="file";input.multiple=true;
  input.onchange=()=>void importAttachments(Array.from(input.files??[]),current);
  input.click();
}
export async function importAttachments(files:File[],current:()=>boolean) {
  if(!files.length || !current()) return;
  if(converting()) {toast("Finish reading the current file first.",true);return;}
  const owner=route();
  pending.add(owner);emit("composer");
  try {
    for(const file of files) {
      if(!current()) return;
      const name=file.name;
      try {
        if(!/\.(png|jpg|jpeg|webp|gif)$/i.test(name)) {
          const text=await readDocument(file,current);
          if(current()) add(name+(isRecording(name)?".transcript.txt":""),text);
        } else {
          if(file.size>32*1024*1024) throw Error("Choose a smaller image.");
          const img=await createImageBitmap(file);
          try {
            const canvas=document.createElement("canvas");
            const scale=Math.min(1,1920/Math.max(img.width,img.height));
            canvas.width=Math.max(1,Math.round(img.width*scale));canvas.height=Math.max(1,Math.round(img.height*scale));
            const ctx=canvas.getContext("2d")!;
            ctx.fillStyle="white";ctx.fillRect(0,0,canvas.width,canvas.height);
            ctx.drawImage(img,0,0,canvas.width,canvas.height);
            if(current()) add(name,jpeg(canvas),"picture");
          } finally {img.close();}
        }
      } catch(e) {
        if(current()) toast(name+" · "+((e as Error)?.message || "Could not read the file. Export a text version."),true);
      }
    }
  } finally {pending.delete(owner);emit("composer");}
}
function jpeg(canvas:HTMLCanvasElement) {
  for(const quality of [.94,.84,.72,.6,.48,.36]) {
    const data=canvasJpeg(canvas,quality);
    if(data) return data;
  }
  throw Error("Image is too detailed. Crop it or use a smaller screenshot.");
}

const mounted=new WeakMap<Element,Chip>();
export function renderAttachments(host:HTMLElement) {
  const files=state.chips.filter(c=>["picture","document"].includes(c.kind));
  const key=JSON.stringify([route(),getLang(),converting(),...files.map(c=>c.label)]);
  const previous=host.querySelector<HTMLElement>(".upload-items");
  if(host.dataset.key===key && (!files.length || (previous && files.every((c,i)=>{
    const item=previous.children[i];
    return item && mounted.get(item)===c && (c.kind!=="picture" || item.querySelector("img")?.src===c.text);
  })))) return;
  const expanded=host.dataset.owner===route() && host.querySelector("details")?.open;
  host.dataset.owner=route();
  host.dataset.key=key;
  host.replaceChildren();
  const list=document.createElement("div");
  list.className="upload-items";
  if(files.length>1) {
    const tray=document.createElement("details");
    tray.open=!!expanded;
    const kinds=[...new Set(files.map(c=>c.label.split(".").pop()!.toUpperCase()))];
    const summary=document.createElement("summary");
    summary.innerHTML=icon("file",15)+"<span>"+files.length+(getLang()==="es"?" archivos":" files")+"</span>"+
      '<span class="upload-types ell">'+esc(kinds.join(" · "))+"</span>"+icon("chev",14);
    tray.append(summary,list);
    host.append(tray);
  } else if(files.length) host.append(list);
  for(const c of files) {
    const tile=document.createElement("span");
    mounted.set(tile,c);
    tile.className="upload-chip";
    const picture=c.kind==="picture";
    const open=fileButton(c.label,picture?c.text:undefined);
    open.onclick=()=>picture ? void editPicture(c.label,c.text!,c) : viewText(c.label,c.text!);
    const remove=document.createElement("button");
    remove.type="button";remove.title="Remove "+c.label;remove.setAttribute("aria-label",remove.title);
    remove.innerHTML=icon("x",12);
    remove.onclick=()=>{state.chips=state.chips.filter(chip=>chip!==c);emit("composer");};
    tile.append(open,remove);list.append(tile);
  }
  if(converting()) host.insertAdjacentHTML("beforeend",'<span role="status">Reading files locally…</span>');
}
function fileButton(name:string,src?:string) {
  const b=document.createElement("button");
  b.type="button";b.className="upload-open";b.title="Open "+name;b.setAttribute("aria-label",b.title);
  b.innerHTML=(src?"":icon("file",16))+'<span class="ell">'+esc(name)+'</span>';
  if(src) {const image=new Image();image.src=src;image.alt="";b.prepend(image);}
  return b;
}
export function sentAttachments(m:Message,host:HTMLElement) {
  if(m.role!=="user") return;
  const files=document.createElement("div"); files.className="upload-history";
  if(Array.isArray(m.meta?.documents)) for(const d of m.meta.documents) {
    if(typeof d?.name!=="string"||typeof d.text!=="string") continue;
    const b=fileButton(d.name); b.onclick=()=>viewText(d.name,d.text);files.append(b);
  }
  const images=sentImages.get(JSON.stringify([route(),m.id]));
  if(images) for(const image of images) {
    const b=fileButton(image.name,image.text);b.onclick=()=>void editPicture(image.name,image.text);files.append(b);
  } else if(m.meta?.mediaFrames?.count) files.append("Images sent · "+m.meta.mediaFrames.count);
  if(files.childNodes.length) host.append(files);
}
export function rememberPictures(id:string,images:Snapshot[]) {
  if(!id || !images.length) return;
  sentImages.set(JSON.stringify([route(),id]),images);
  if(sentImages.size>20) sentImages.delete(sentImages.keys().next().value!);
}
export async function imagePayload(chips:Chip[],prompt:string) {
  const selected=pictures(chips);
  if(selected.length!==chips.length) {toast("Send images separately from other attachments.",true);return null;}
  const target=mediaRoute();
  const selection={frames:selected.map((c,i)=>({timestampSec:i,dataUrl:c.text!})),segments:[]};
  try {
    const capability=await checkMediaTarget(selection);
    if(!capability || target!==mediaRoute()) return null;
    const result=await prepareMediaSend(chips,prompt,{selection,capability});
    return result;
  } catch(e) {toast((e as Error).message,true);return null;}
}

function viewer(name:string) {
  const d=document.createElement("dialog");
  d.className="attachment-view";d.setAttribute("aria-label",name);
  d.innerHTML=`<header><strong class="ell">${esc(name)}</strong><button title="Close" aria-label="Close">${icon("x",16)}</button></header>`;
  d.querySelector("button")!.onclick=()=>d.close();
  d.onclose=()=>d.remove();
  document.body.append(d);
  return d;
}
function viewText(name:string,text:string) {
  const d=viewer(name);
  const pre=document.createElement("pre");pre.tabIndex=0;pre.textContent=text;pre.dir="auto";
  const copy=document.createElement("button");copy.textContent="Copy text";
  copy.onclick=async()=>{try{await navigator.clipboard.writeText(text);copy.textContent="Copied";}catch{copy.textContent="Select text to copy";}};
  if(!/\.(?:txt|md|markdown|pdf|docx|epub|pptx|odt|odp)$/i.test(name)) pre.className="source";
  d.querySelector("header")!.lastElementChild!.before(copy);
  d.append(pre);d.showModal();
}

async function editPicture(name:string,src:string,chip?:Chip) {
  const owner=route();
  const current=()=>route()===owner && (!chip||state.chips.includes(chip));
  const img=new Image();img.src=src;await img.decode();
  if(!current() || document.querySelector(".picture-view[open]")) return;
  const d=viewer(name);
  d.classList.add("picture-view");
  d.style.setProperty("--image-width",img.naturalWidth+"px");
  d.style.setProperty("--image-ratio",String(img.naturalWidth/img.naturalHeight));
  const canvas=document.createElement("canvas");
  canvas.width=img.width;canvas.height=img.height;
  canvas.style.aspectRatio=img.width+"/"+img.height;
  const ctx=canvas.getContext("2d")!;
  const bar=document.createElement("div");bar.className="ink-tools";
  bar.innerHTML=`<button aria-label="Draw" title="Draw" aria-pressed="false">${icon("edit",17)}</button>
    <button title="Red" aria-label="Red" style="--ink:#ef3649"></button>
    <button title="Blue" aria-label="Blue" style="--ink:#1570ef"></button>
    <button title="Undo" disabled>Undo</button><button>${chip?"Use text instead":"Attach text"}</button>
    <button class="btn-cta" title="${chip?"Use image":"Attach copy"}">${chip?"Use image":"Attach copy"}</button>`;
  const [draw,red,blue,undo,ocr,save]=Array.from(bar.querySelectorAll("button"));
  const frame=document.createElement("div");frame.className="ink-stage";frame.append(canvas);
  d.append(frame,bar);d.showModal();
  const lines:{color:string;points:number[][]}[]=[];
  let color="#ef3649",pointer:number|undefined;
  const mode=(on:boolean)=>{
    draw.setAttribute("aria-pressed",String(on));
    canvas.classList.toggle("drawing",on);
    for (const swatch of [red,blue]) swatch.setAttribute("aria-pressed",String(on && color===swatch.style.getPropertyValue("--ink")));
  };
  draw.onclick=()=>mode(!canvas.classList.contains("drawing"));
  for(const b of [red,blue]) b.onclick=()=>{color=b.style.getPropertyValue("--ink");mode(true);};
  function redraw() {
    ctx.drawImage(img,0,0);ctx.lineCap=ctx.lineJoin="round";ctx.lineWidth=Math.max(2,img.width/320);
    for (const line of lines) {
      ctx.strokeStyle=line.color;ctx.beginPath();ctx.moveTo(line.points[0][0],line.points[0][1]);
      for(const [x,y] of line.points) ctx.lineTo(x,y);
      ctx.stroke();
    }
    undo.disabled=!lines.length;
  }
  redraw();
  function point(e:PointerEvent) {
    const r=canvas.getBoundingClientRect();
    return [(e.clientX-r.left)*canvas.width/r.width,(e.clientY-r.top)*canvas.height/r.height];
  }
  canvas.onpointerdown=e=>{
    if(pointer!==undefined||e.button!==0||!canvas.classList.contains("drawing"))return;
    pointer=e.pointerId;canvas.setPointerCapture(pointer);
    lines.push({color,points:[point(e)]});
  };
  canvas.onpointermove=e=>{if(e.pointerId===pointer){lines.at(-1)!.points.push(point(e));redraw();}};
  canvas.onlostpointercapture=()=>{pointer=undefined;};
  undo.onclick=()=>{lines.pop();redraw();};
  save.onclick=()=>{
    if(!current()) {d.close();return;}
    try {
      const data=lines.length?jpeg(canvas):src;
      if(chip) {chip.text=data;emit("composer");} else add(name,data,"picture");
      d.close();
    }catch(e){toast((e as Error).message,true);}
  };
  ocr.onclick=async()=>{
    const reader=localOcr(current);
    ocr.disabled=true;ocr.textContent="Reading…";
    try {
      const words=await reader.read(canvas);
      if(!d.open || !current()) return;
      if(!words) throw Error("No text found");
      add(name+".ocr.txt","[OCR]\n"+words);
      if(chip) state.chips=state.chips.filter(c=>c!==chip);
      emit("composer");d.close();viewText(name+".ocr.txt","[OCR]\n"+words);
    } catch(e) {ocr.textContent="Try again";ocr.title=(e as Error).message;d.querySelector("strong")!.textContent=ocr.title;} finally {ocr.disabled=false;await reader.close();}
  };
}
