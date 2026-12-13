import { acts } from "./actions";
import { q } from "./api";
import { esc, icon } from "./dom";
import { getLang } from "./i18n";
import { showPanel } from "./panels";
import { artifactAvailability, loadArtifacts } from "./data";
import { revealReviewCopy } from "./review-board";
import { revealStarter } from "./schedules-view";
import { activeThread, inProject, missingWorktree, state, toast } from "./state";
import "./thread-content.css";

const say = (en:string, es:string) => getLang()==="es" ? es : en;
const owner = () => JSON.stringify([state.projectId,state.threadId,state.worktree]);
const threadButton = () => document.createElement("button");
const mediaKind = (path:string) => /\.(png|jpe?g|gif|webp)$/i.test(path) ? "img"
  : /\.(mp3|wav|m4a|flac|ogg)$/i.test(path) ? "audio"
  : /\.(mp4|webm|mov|mkv|avi)$/i.test(path) ? "video" : "";

// Only relative paths in the active working copy. Never fetch model-supplied
// web images or hand file URLs to the OS. The server enforces file access.
function fileLink(el:HTMLElement) {
  const marked=el.dataset.projectPath;
  let path=marked || el.textContent || "";
  path=path.replace(/#L\d+(?:-L?\d+)?$|:\d+(?::\d+)?$/,"");
  if (!marked && !/^(?:\.\/)?(?:[\w.-]+\/)+[\w.-]+\.[a-z0-9]{1,12}$/i.test(path)) return;
  if (marked) {
    try { path=decodeURIComponent(path); } catch {return;}
  }
  path=path.replace(/^\.\//,"");
  if(!path || path.length>512 || /[?#:%\\\x00-\x1f]/.test(path) ||
      path.split("/").some(s=>!s || s==="." || s==="..")) return;
  const b=threadButton();
  b.type="button";
  b.className="thread-file";
  b.dataset.act="thread-file";
  b.dataset.path=path;
  b.dataset.owner=owner();
  const media=mediaKind(path);
  const description=media==="img"?say("Image","Imagen"):media==="audio"?"Audio":media==="video"?"Video":say("File","Archivo");
  b.title=description+" · "+path;
  b.setAttribute("aria-label",b.title+" · "+el.textContent);
  if(media) b.setAttribute("aria-expanded","false");
  b.innerHTML=icon(media==="audio"?"speaker":media==="video"?"play":media?"image":"folder",14);
  const label=document.createElement("span");
  label.append(...el.childNodes);
  b.append(label);
  el.replaceWith(b);
}

// Never dispatch model-supplied action names. Each destination below opens
// existing UI, without running, sending, applying or approving anything.
const destinations = new Map([
  ["review",["layers","Review","Revisión"]], ["template",["clock","Template","Plantilla"]],
  ["message",["reply","Message","Mensaje"]], ["transcript",["transcript","Transcript","Transcripción"]],
  ["work",["layers","Work","Trabajo"]], ["changes",["branch","Changes","Cambios"]],
  ["files",["folder","Files","Archivos"]], ["context",["book","Context","Contexto"]],
  ["fleet",["layers","Fleet","Fleet"]], ["plan",["layers","Plan","Plan"]],
  ["checks",["layers","Checks","Comprobaciones"]], ["modes",["layers","Modes","Modos"]],
  ["browser",["globe","Browser","Navegador"]], ["schedules",["clock","Schedules","Horarios"]],
  ["settings",["gear","Settings","Configuración"]], ["extensions",["layers","Extensions","Extensiones"]],
  ["code-review",["branch","Code Review","Revisión de código"]], ["security",["shield","Security","Seguridad"]]
]);
const settings = new Set(["general","appearance","voice","providers","connectors","github","workspace","git","browser","shield"]);

function destination(raw:string) {
  const match=/^([a-z-]+)(?:\/([^/?#]+))?$/i.exec(raw);
  if (!match || raw.length>600) return;
  const key=match[1].toLowerCase(), info=destinations.get(key);
  if (!info) return;
  let id="";
  try { id=decodeURIComponent(match[2] ?? ""); } catch {return;}
  if (/[\x00-\x1f\\]/.test(id)) return;
  if (id && !["template","message","transcript","review","settings"].includes(key)) return;
  if (!id && ["template","message","transcript"].includes(key)) return;
  if (key==="settings" && id && !settings.has(id)) return;
  const [glyph,en,es]=info;
  return {key,id,glyph,title:say(en,es)};
}

function workbenchLink(el:HTMLElement) {
  const raw=el.dataset.workbenchLink!;
  const to=destination(raw);
  if (!to) return;
  const b=threadButton();
  b.type="button";
  b.className="thread-file thread-destination";
  b.dataset.act="thread-navigate";
  b.dataset.target=raw;
  b.dataset.owner=owner();
  b.title="VectoCode · "+to.title+(to.id?" · "+to.id:"");
  b.innerHTML=icon(to.glyph,14);
  const label=document.createElement("span");
  if (el.textContent?.toLowerCase().startsWith("vectocode://")) label.textContent=to.title;
  else label.append(...el.childNodes);
  b.append(label);
  b.setAttribute("aria-label",label.textContent+" · "+b.title);
  el.replaceWith(b);
}

function scopedReview(key:string) {
  const thread=activeThread();
  if (!thread || thread.archived || !inProject(thread.projectId) ||
      (thread.worktree || "main")!==state.worktree || missingWorktree() || !artifactAvailability()) return;
  const items=state.artifacts.filter(a=>a.threadId===thread.id && inProject(a.projectId)
    && (a.worktree ? a.worktree===state.worktree : !a.reviewCopy)
    && !a.id.startsWith("tmp-") && !a.previewUrl);
  const found=items.filter(a=>a.id===key || a.title===key);
  return found.length===1 ? found[0] : undefined;
}

let navigation=0;
async function navigate(b:HTMLElement,event:Event) {
  const request=++navigation;
  const to=destination(b.dataset.target ?? "");
  const current=()=>b.isConnected && state.view==="chat" && b.dataset.owner===owner() && request===navigation;
  const missing=()=>toast(say("This destination isn’t available in this chat. Check the link or working copy.",
    "Este destino no está disponible en este chat. Revisa el enlace o la copia de trabajo."),true);
  if (!to || !current()) return;
  const {key,id}=to;
  switch (key) {
    case "review": {
      if (!id) return showPanel("outputs");
      await loadArtifacts();
      if (!current()) return;
      const item=scopedReview(id);
      if (!item || !revealReviewCopy(item)) missing();
      return;
    }
    case "template":
      if (!revealStarter(id)) missing();
      return;
    case "message": {
      const target=document.querySelector<HTMLElement>(`#thread-col [data-reply-source="${CSS.escape(id)}"]`);
      if (!target) return missing();
      target.scrollIntoView({block:"center"});
      target.focus({preventScroll:true});
      return;
    }
    case "transcript": {
      const button=document.querySelector<HTMLButtonElement>(`#thread-col [data-act="open-transcript"][data-session-id="${CSS.escape(id)}"]`);
      if (!button) return missing();
      button.click();
      return;
    }
    case "settings":
      b.dataset.sec=id||"general";
      return acts["open-set-sec"](b,event);
    case "schedules": case "extensions":
      b.dataset.view=key;
      return acts["nav"](b,event);
    case "security": case "code-review":
      b.dataset.check=key==="security"?"security":"review";
      return acts["project-checks"](b,event);
    case "fleet": case "modes": case "plan": case "checks":
      return showPanel("work",key);
    case "files": case "changes": case "work": case "context": case "browser":
      return showPanel(key);
  }
}

export function organizeAnswer(row:HTMLElement) {
  for (const el of row.querySelectorAll<HTMLElement>("[data-workbench-link]")) workbenchLink(el);
  for(const el of row.querySelectorAll<HTMLElement>("[data-project-path], .md-inline-code")) {
    if(!el.closest("a,button,[data-project-path] .md-inline-code")) fileLink(el);
  }
  const blocks=row.querySelectorAll<HTMLElement>(".md-code-wrap,.md-table-wrap");
  for(const box of blocks) {
    const table=box.querySelector("table");
    const lang=box.dataset.language?.toLowerCase() ?? "";
    const plain=!table && ["","text","txt","plain","plaintext","copy"].includes(lang);
    const html=["html","htm"].includes(lang);
    const body=table ?? box.querySelector("pre")!;
    const length=table ? table.rows.length-1 : body.textContent!.split("\n").length;
    const title=table?say("Table","Tabla"):plain?say("Text","Texto"):lang.toUpperCase();
    const copy=table?say("Copy table","Copiar tabla"):plain?say("Copy text","Copiar texto"):say("Copy code","Copiar código");
    const frame=document.createElement("section");
    frame.className="thread-block";
    if(plain) frame.classList.add("thread-plain");
    const size=length>10 ? " · "+length+" "+(table?say("rows","filas"):say("lines","líneas")) : "";
    frame.innerHTML=`<details ${length<=14?"open":""}>
      <summary>${esc(title+size)}</summary><div class="thread-payload" tabindex="0"></div></details>
      <div class="thread-block-tools">${html?`<button type="button" data-act="thread-preview" aria-pressed="false">${say("Preview","Vista previa")}</button>`:""}
        <button type="button" data-act="thread-copy" title="${copy}">${icon("copy",13)}${copy}</button></div>`;
    box.replaceWith(frame);
    frame.querySelector(".thread-payload")!.append(body);
  }
}

// Render a structural preview, not a live web page. Only text and known HTML
// elements cross the inert template boundary. Discard every input attribute.
function safePreview(source:string) {
  const template=document.createElement("template");
  template.innerHTML=source;
  const allowed=new Set("article section header footer main aside nav div span p h1 h2 h3 h4 h5 h6 strong em b i u s br hr blockquote pre code ul ol li table thead tbody tr th td figure figcaption small mark sub sup".split(" "));
  const clean=document.createElement("div");
  function visit(node:Node, parent:HTMLElement, depth:number) {
    if(node.nodeType===Node.TEXT_NODE) {parent.append(node.textContent ?? "");return;}
    if(!(node instanceof Element) || depth>40 || /^(script|style|iframe|object|svg|math|template|title)$/i.test(node.localName)) return;
    const target=allowed.has(node.localName)?document.createElement(node.localName):parent;
    if(target!==parent) parent.append(target);
    for(const child of node.childNodes) visit(child,target,depth+1);
  }
  for(const node of template.content.childNodes) visit(node,clean,0);
  const frame=document.createElement("iframe");
  frame.title=say("Static HTML preview","Vista previa HTML estática");
  frame.setAttribute("sandbox","");
  frame.srcdoc=`<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'; base-uri 'none'; form-action 'none'; style-src 'unsafe-inline'"><style>body{font:16px/1.5 system-ui;overflow-wrap:anywhere;padding:8px}pre{white-space:pre-wrap}th,td{padding:4px;border:1px solid #ddd}</style>${clean.innerHTML}`;
  return frame;
}

export function initThreadContent() {
  acts["thread-navigate"]=navigate;
  acts["copy-review-link"]=async b=>{
    const item=scopedReview(b.dataset.id ?? "");
    if (!item) return toast(say("Open the original chat first.","Abre el chat original primero."),true);
    try {
      await navigator.clipboard.writeText("vectocode://review/"+encodeURIComponent(item.id));
      toast(say("Review link copied","Enlace de revisión copiado"));
    } catch { toast(say("Clipboard unavailable","Portapapeles no disponible"),true); }
  };
  acts["thread-copy"]=async b=>{
    const frame=b.closest(".thread-block")!;
    const table=frame.querySelector("table");
    // Export plain TSV. Protect cells that spreadsheet apps interpret as formulas.
    const text=table ? Array.from(table.rows,r=>Array.from(r.cells,c=>{
      const cell=(c.textContent??"").replace(/[\t\r\n]+/g," ");
      return /^\s*[=+@-]/.test(cell) && !/^[+-]?\d+(\.\d+)?$/.test(cell.trim()) ? "'"+cell : cell;
    }).join("\t")).join("\n") : frame.querySelector("code")?.textContent ?? "";
    try { await navigator.clipboard.writeText(text); toast(say("Copied","Copiado")); }
    catch { toast(say("Clipboard unavailable. Select the text to copy it.","Portapapeles no disponible. Selecciona el texto para copiarlo."),true); }
  };
  acts["thread-preview"]=b=>{
    const details=b.closest(".thread-block")!.querySelector("details")!;
    const code=details.querySelector("pre")!;
    if ((code.textContent?.length ?? 0)>200000) {
      toast(say("Preview is limited to 200,000 characters. Copy the source to see it all.","La vista previa admite hasta 200,000 caracteres. Copia el código completo."),true);
      return;
    }
    const old=details.querySelector("iframe");
    details.open=true;
    if(old) old.remove();
    else code.after(safePreview(code.textContent??""));
    code.hidden=!old;
    b.setAttribute("aria-pressed",String(!old));
    b.textContent=old?say("Preview","Vista previa"):say("Source","Código");
  };
  acts["thread-file"]=(b,event)=>{
    if (!b.isConnected || b.dataset.owner!==owner() || !state.projectId || missingWorktree()) {
      toast(say("Open the original project and working copy first.","Abre primero el proyecto y la copia originales."),true);return;
    }
    const path=b.dataset.path!;
    const kind=mediaKind(path);
    if(!kind) {
      b.dataset.wt=state.worktree;
      showPanel("files");
      return acts["tree-file"](b,event);
    }
    const old=b.nextElementSibling;
    if(old?.classList.contains("thread-media")) {
      const player=old.querySelector<HTMLMediaElement>("audio,video");
      if (player) { player.pause(); player.onerror=null; player.removeAttribute("src"); player.load(); }
      old.remove(); b.setAttribute("aria-expanded","false");return;
    }
    const wrap=document.createElement("span");
    wrap.className="thread-media";
    const media=document.createElement(kind);
    if(media instanceof HTMLImageElement) media.alt=b.textContent || path;
    else { media.controls=true; media.preload="metadata"; }
    media.setAttribute("aria-label",path);
    media.onerror=()=>{wrap.textContent=say("Preview unavailable. Check the file in this working copy.","Vista no disponible. Revisa el archivo en esta copia.");};
    media.src="/api/media/stream"+q({project_id:state.projectId,worktree:state.worktree,path});
    wrap.append(media);
    b.after(wrap);
    b.setAttribute("aria-expanded","true");
  };
}
