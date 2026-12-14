import { proposedGoal, useAsTeamGoal } from "./fleet";
import { fileActions,inlineResult } from "./output-files";
import { showDetailedSteps } from "./appearance";
import { acts } from "./actions";
import { q } from "./api";
import { esc, icon } from "./dom";
import { getLang } from "./i18n";
import { showPanel } from "./panels";
import { artifactAvailability, loadArtifacts } from "./data";
import { revealReviewCopy } from "./review-board";
import { revealStarter } from "./schedules-view";
import { activeThread, inProject, missingWorktree, state, toast } from "./state";
import { brandIcon } from "./brand-icons";
import type { Message, RunWorkerEvent, ThreadRun } from "./types";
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
  b.setAttribute("aria-expanded","false");
  if (!media) b.setAttribute("role","link");
  const label=document.createElement("span");
  label.append(...el.childNodes);
  b.append(label);
  el.replaceWith(b);
}

// Never dispatch model-supplied action names. Each destination below opens
// existing UI, without running, sending, applying or approving anything.
const destinations = new Map([
  ["review",["Review","Revisión"]], ["template",["Template","Plantilla"]],
  ["message",["Message","Mensaje"]], ["transcript",["Transcript","Transcripción"]],
  ["work",["Work","Trabajo"]], ["changes",["Changes","Cambios"]],
  ["files",["Files","Archivos"]], ["context",["Context","Contexto"]],
  ["fleet",["Fleet","Fleet"]], ["plan",["Plan","Plan"]],
  ["checks",["Checks","Comprobaciones"]], ["modes",["Modes","Modos"]],
  ["browser",["Browser","Navegador"]], ["schedules",["Schedules","Horarios"]],
  ["settings",["Settings","Configuración"]], ["extensions",["Extensions","Extensiones"]],
  ["code-review",["Code Review","Revisión de código"]], ["security",["Security","Seguridad"]]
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
  const [en,es]=info;
  return {key,id,title:say(en,es)};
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
  b.setAttribute("role","link");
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
    case "fleet": {
      const messageId = b.closest<HTMLElement>("[data-message]")?.dataset.message;
      const message = state.messages.find(m => m.id === messageId);
      if (message && proposedGoal(message)) return useAsTeamGoal(message);
      return showPanel("work", key);
    }
    case "modes": case "plan": case "checks":
      return showPanel("work",key);
    case "files": case "changes": case "work": case "context": case "browser":
      return showPanel(key);
  }
}

// Compact machine values inside prose without replacing the surrounding sentence.
// Keep actual text available for selection, and leave clipboard data and tables alone.
function foldValues(row:HTMLElement) {
  if (showDetailedSteps()) return;
  function fold(label:string,content:Node) {
    const box=document.createElement("details");
    box.className="thread-value";
    const summary=document.createElement("summary");
    summary.textContent=label;
    const payload=document.createElement("span");
    payload.className="payload";
    payload.append(content);
    box.append(summary,payload);
    return box;
  }
  for (const a of row.querySelectorAll<HTMLAnchorElement>("a.md-link")) {
    if (a.closest("table,pre") || a.href.length<110 || !a.textContent?.includes("/…")) continue;
    const full=a.cloneNode(false) as HTMLAnchorElement;
    full.textContent=a.href;
    a.replaceWith(fold(a.hostname+say(" · Full address"," · Dirección completa"),full));
  }
  const walker=document.createTreeWalker(row,NodeFilter.SHOW_TEXT);
  const nodes:Text[]=[];
  while (walker.nextNode()) {
    const text=walker.currentNode as Text;
    if (text.length>=24 && !text.parentElement?.closest("pre,button,a,table,summary,details")) nodes.push(text);
  }
  for (const text of nodes) {
    const value=text.data;
    const parts=document.createDocumentFragment();
    let end=0;
    for (const m of value.matchAll(/(?:[a-f\d]{40,}|\d{24,}|[\x21-\x7e]{96,}|(?:[\d.-]{1,18}[,; ]+){24,}[\d.-]+)/gi)) {
      const raw=m[0];
      parts.append(value.slice(end,m.index));
      const label=/^[\d\s.,;-]+$/.test(raw)?say("Number sequence","Secuencia numérica"):
        /[\\/]/.test(raw)?say("Long path or value","Ruta o valor largo"):say("Long value","Valor largo");
      parts.append(fold(label+" · "+raw.length+say(" characters"," caracteres"),document.createTextNode(raw)));
      end=m.index+raw.length;
    }
    if (end) { parts.append(value.slice(end)); text.replaceWith(parts); }
  }
}

// Preserve authored breaks. Only add visual breathing room to long, unmarked
// paragraphs where a locale-aware sentence boundary is available.
function formatProse(row:HTMLElement) {
  for (const block of row.querySelectorAll<HTMLElement>(".md-p,.md-h,.md-quote,.md-list,li")) {
    block.dir="auto";
    if (!block.matches(".md-p") || block.childElementCount || typeof Intl.Segmenter!=="function") continue;
    const text=block.textContent ?? "";
    if (text.length<760 || text.includes("\n")) continue;
    const sentences=new Intl.Segmenter(getLang(),{granularity:"sentence"}).segment(text);
    const passages:string[]=[];
    let start=0;
    for (const sentence of sentences) {
      const end=sentence.index+sentence.segment.length;
      if (text.length-end<150) break;
      if (end-start>=320) {
        passages.push(text.slice(start,end));
        start=end;
      }
    }
    if (!start) continue;
    passages.push(text.slice(start));
    block.replaceChildren(...passages.map(part=>{
      const span=document.createElement("span");
      span.className="thread-passage";
      span.textContent=part;
      return span;
    }));
  }
}

export function organizeAnswer(row:HTMLElement) {
  for (const el of row.querySelectorAll<HTMLElement>("[data-workbench-link]")) workbenchLink(el);
  for(const el of row.querySelectorAll<HTMLElement>("[data-project-path], .md-inline-code")) {
    if(!el.closest("a,button,[data-project-path] .md-inline-code")) fileLink(el);
  }
  if (!row.matches(".user-turn")) {
    formatProse(row);
    foldValues(row);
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
    const chars=body.textContent?.length ?? 0;
    const dense=!table && (chars>1200 || (!plain && chars>140 && /\S{100}/.test(body.textContent ?? "")));
    const folded=((table ? length>14 : length>6) || dense) && !showDetailedSteps();
    const size=dense && length<=6 ? " · "+chars+" "+say("characters","caracteres") : ((table ? length>10 : length>6) ? " · "+length+" "+(table?say("rows","filas"):say("lines","líneas")) : "");
    frame.innerHTML=`<details ${folded?"":"open"}>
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
  acts["toggle-user-bubble"] = (b) => {
    const turn = b.closest<HTMLElement>(".user-turn.is-foldable");
    if (turn) toggleUserBubble(turn);
  };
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
  let nextPreview=0;
  acts["thread-file"]=(b,event)=>{
    if (!b.isConnected || b.dataset.owner!==owner() || !state.projectId || missingWorktree()) {
      toast(say("Open the original project and working copy first.","Abre primero el proyecto y la copia originales."),true);return;
    }
    const path=b.dataset.path!;
    const kind=mediaKind(path);
    const old=document.getElementById(b.getAttribute("aria-controls")||"");
    if(old?.classList.contains("thread-media")) {
      const player=old.querySelector<HTMLMediaElement>("audio,video");
      if (player) { player.pause(); player.onerror=null; player.removeAttribute("src"); player.load(); }
      old.remove(); b.removeAttribute("aria-controls"); b.setAttribute("aria-expanded","false");return;
    }
    const wrap=document.createElement("span");
    wrap.className="thread-media";
    const pid=state.projectId, wt=state.worktree;
    wrap.classList.add("thread-result");
    const title=document.createElement("strong");title.textContent=path;
    const tools=document.createElement("span");tools.className="result-tools";
    const files=threadButton();files.className="btn-ghost btn-sm";files.textContent=say("Open in Files","Abrir en Archivos");
    files.onclick=()=>{
      if(!b.isConnected || b.dataset.owner!==owner()) return;
      b.dataset.wt=wt;
      showPanel("files");
      void acts["tree-file"](b,event);
    };
    tools.append(files);
    fileActions(tools,pid,wt,path);
    wrap.append(title,tools);
    // Keep punctuation and other links in their sentence when a file expands.
    wrap.id="thread-preview-"+(++nextPreview);
    b.setAttribute("aria-controls",wrap.id);
    const paragraph=b.closest(".md-p,.md-h");
    if(paragraph) paragraph.after(wrap);
    else (b.closest("li,td,th,.lead-text") || b.parentElement!).append(wrap);
    b.setAttribute("aria-expanded","true");
    if(!kind) return inlineResult(wrap,pid,wt,path,safePreview);
    const media=document.createElement(kind);
    if(media instanceof HTMLImageElement) media.alt=b.textContent || path;
    else { media.controls=true; media.preload="metadata"; }
    media.setAttribute("aria-label",path);
    media.onerror=()=>{media.replaceWith(say("Preview unavailable. Check the file in this working copy.","Vista no disponible. Revisa el archivo en esta copia."));};
    media.src="/api/media/stream"+q({project_id:state.projectId,worktree:state.worktree,path});
    wrap.append(media);
  };
}

export type StepStageStatus = "pending" | "running" | "completed" | "failed";

export interface PairStepperRender {
  signature: string;
  planStatus: StepStageStatus;
  buildStatus: StepStageStatus;
  html: string;
}

const stripModelPrefix = (id: string): string =>
  id.replace(/^(agy|antigravity|codex|claude|local|ollama|lmstudio):/i, "");

function inferProviderHint(provider?: string | null, model?: string | null): string {
  const rawProv = (provider ?? "").trim().toLowerCase();
  if (rawProv && !["default", "local-plan", "local-check"].includes(rawProv)) {
    return rawProv === "agy" ? "antigravity" : rawProv;
  }
  const rawModel = (model ?? "").trim();
  if (!rawModel) return "";
  if (/^(agy|antigravity):|\bgemini\b/i.test(rawModel)) return "antigravity";
  if (/^claude:|\bclaude\b|^(opus|sonnet|haiku)\b/i.test(rawModel)) return "claude";
  if (/^codex:|\bgpt-|\bo[134]-/i.test(rawModel)) return "codex";
  if (/^ollama:/i.test(rawModel)) return "ollama";
  if (/^lmstudio:/i.test(rawModel)) return "lmstudio";
  if (/^local:/i.test(rawModel)) return "local";
  return "";
}

function providerDisplayName(hint: string): string {
  const key = hint.toLowerCase();
  if (key === "antigravity" || key === "agy") return "Antigravity";
  if (key === "claude") return "Claude";
  if (key === "codex") return "Codex";
  if (key === "ollama") return "Ollama";
  if (key === "lmstudio") return "LM Studio";
  if (key === "local") return "Local";
  const found = state.providers.find((p) => p.id.toLowerCase() === key);
  if (found) return found.name.replace(/\s+CLI$/i, "").trim() || found.name;
  return hint ? hint.charAt(0).toUpperCase() + hint.slice(1) : "";
}

function formatEffortLabel(effort?: string | null): string {
  const low = (effort ?? "").trim().toLowerCase();
  if (!low || low === "default") return "";
  if (low === "low" || low === "minimal" || low === "none") return say("Low", "Bajo");
  if (low === "medium" || low === "med") return say("Medium", "Medio");
  if (low === "high") return say("High", "Alto");
  if (low === "max" || low === "xhigh" || low === "ultra" || low === "persistent") return say("Extra High", "Extra alto");
  return low.charAt(0).toUpperCase() + low.slice(1);
}

function formatModelLabel(model?: string | null, providerHint?: string | null): string {
  const raw = (model ?? "").trim();
  if (!raw) return providerDisplayName(providerHint ?? "") || say("Waiting", "En espera");
  const bare = stripModelPrefix(raw);
  for (const p of state.providers) {
    const item = p.modelItems?.find((m) => m.id === raw || stripModelPrefix(m.id) === bare);
    if (item?.label) {
      const cleaned = item.label
        .replace(/\s*\((None|Minimal|Low|Medium|Med|High|XHigh|Max)\)\s*$/i, "")
        .replace(/\s*\(Claude\s+[^)]*alias\)\s*$/i, "")
        .trim();
      if (cleaned) return cleaned;
    }
  }
  const base = bare.replace(/-(none|minimal|low|medium|med|high|xhigh|max)$/i, "");
  const low = base.toLowerCase();
  if (low === "opus") return "Claude Opus";
  if (low === "sonnet") return "Claude Sonnet";
  if (low === "haiku") return "Claude Haiku";
  const claudeVer = /^claude-(opus|sonnet|haiku|fable)-(\d+)(?:-(\d+))?(?:\[(.+)\])?$/i.exec(base);
  if (claudeVer) {
    const fam = claudeVer[1].charAt(0).toUpperCase() + claudeVer[1].slice(1).toLowerCase();
    const ver = claudeVer[3] ? `${claudeVer[2]}.${claudeVer[3]}` : claudeVer[2];
    return `Claude ${fam} ${ver}${claudeVer[4] ? ` (${claudeVer[4].toUpperCase()})` : ""}`;
  }
  const parts = base.split(/[-_]+/).filter(Boolean).map((seg) => {
    if (/^gpt$/i.test(seg)) return "GPT";
    if (/^o\d+$/i.test(seg)) return seg.toLowerCase();
    if (/^\d+(?:\.\d+)*$/.test(seg)) return seg;
    return seg.charAt(0).toUpperCase() + seg.slice(1);
  });
  return parts.join(" ").replace(/\bGPT (\d)/g, "GPT-$1") || base;
}

function statusGlyphSvg(status: StepStageStatus, settled = false): string {
  if (status === "completed") {
    return `<svg class="vc-chk-svg${settled ? " is-settled" : ""}" viewBox="0 0 16 16" aria-hidden="true"><path class="vc-chk-path" d="M3.25 8.5l3.1 3.1L12.75 5"/></svg>`;
  }
  if (status === "failed") {
    return `<svg class="vc-chk-svg is-fail" viewBox="0 0 16 16" aria-hidden="true"><path d="M4.5 4.5l7 7M11.5 4.5l-7 7"/></svg>`;
  }
  if (status === "running") {
    return `<span class="vc-live-ring" aria-hidden="true"><span class="vc-live-core"></span></span>`;
  }
  return `<span class="vc-wait-ring" aria-hidden="true"></span>`;
}

export function toolStatusMarkHtml(status: string, settled = false): string {
  if (status === "done") {
    return `<span class="lt-dot is-done" aria-hidden="true">${statusGlyphSvg("completed", settled)}</span>`;
  }
  if (status === "error") {
    return `<span class="lt-dot is-error" aria-hidden="true">${statusGlyphSvg("failed", true)}</span>`;
  }
  if (status === "running") {
    return `<span class="lt-dot is-running" aria-hidden="true"><span class="vc-live-core"></span></span>`;
  }
  return `<span class="lt-dot" aria-hidden="true"></span>`;
}

export function workerStatusMarkHtml(status: string, settled = false): string {
  const mapped: StepStageStatus = status === "completed" ? "completed"
    : status === "failed" ? "failed"
    : status === "running" ? "running"
    : "pending";
  return `<span class="vc-wk-ind is-${mapped}" aria-hidden="true">${statusGlyphSvg(mapped, settled)}</span>`;
}

function normalizeStageStatus(raw?: string, runStatus?: string): StepStageStatus {
  if (raw === "completed") return "completed";
  if (raw === "failed") return "failed";
  if (raw === "running") return runStatus === "canceled" || runStatus === "error" ? "failed" : "running";
  return "pending";
}

export function buildPairStepper(
  run: ThreadRun,
  workers: RunWorkerEvent[],
  prev?: { plan?: StepStageStatus; build?: StepStageStatus },
): PairStepperRender | null {
  const planner = workers.find((w) => w.worker === "planner");
  const executor = workers.find((w) => w.worker === "executor");
  if (!planner && !executor) return null;

  const thread = run.threadId === state.threadId
    ? activeThread()
    : state.threads.find((t) => t.id === run.threadId);
  const configuredExecModel = (thread?.executorModel ?? (run.threadId === state.threadId ? state.executorModel : "") ?? "").trim();
  const configuredExecEffort = (thread?.executorEffort ?? (run.threadId === state.threadId ? state.executorEffort : "") ?? "").trim();

  const planStatus: StepStageStatus = planner
    ? normalizeStageStatus(planner.status, run.status)
    : "completed";
  const buildStatus: StepStageStatus = executor
    ? normalizeStageStatus(executor.status, run.status)
    : "pending";

  const planModelRaw = planner?.model || run.model || thread?.model || "";
  const planProv = inferProviderHint(planner?.provider || run.provider || thread?.provider, planModelRaw);
  const planEffortRaw = planner?.effort || thread?.effort || (run.threadId === state.threadId ? state.effort : "") || "";

  const buildModelRaw = executor?.model || configuredExecModel || (run.gear === "VectoFlow" ? run.model : "") || "";
  const buildProv = inferProviderHint(executor?.provider, buildModelRaw);
  const buildEffortRaw = executor?.effort || configuredExecEffort || (run.gear === "VectoFlow" ? planEffortRaw : "");

  const planLabel = formatModelLabel(planModelRaw, planProv);
  const buildLabel = buildModelRaw ? formatModelLabel(buildModelRaw, buildProv) : say("Executor", "Ejecutor");
  const planEffort = formatEffortLabel(planEffortRaw);
  const buildEffort = formatEffortLabel(buildEffortRaw);

  const handoff: "priming" | "active" | "done" | "failed" =
    planStatus === "completed" && buildStatus === "completed" ? "done"
    : planStatus === "failed" || buildStatus === "failed" || (run.status === "canceled" && buildStatus !== "completed") ? "failed"
    : planStatus === "completed" && (buildStatus === "running" || (buildStatus === "pending" && run.status === "running")) ? "active"
    : "priming";

  const isActive = run.status === "running" || planStatus === "running" || buildStatus === "running" || handoff === "active";
  const planStateText = planStatus === "completed" ? say("Done", "Listo")
    : planStatus === "running" ? say("Planning", "Planeando")
    : planStatus === "failed" ? (run.status === "canceled" ? say("Stopped", "Detenido") : say("Failed", "Error"))
    : say("Queued", "En cola");
  const buildStateText = buildStatus === "completed" ? say("Done", "Listo")
    : buildStatus === "running" ? say("Building", "Construyendo")
    : buildStatus === "failed" ? (run.status === "canceled" ? say("Stopped", "Detenido") : say("Failed", "Error"))
    : handoff === "failed" ? say("Skipped", "Omitido")
    : say("Queued", "En cola");

  const planSettled = planStatus === "completed" && prev?.plan === "completed";
  const buildSettled = buildStatus === "completed" && prev?.build === "completed";

  const planTip = [providerDisplayName(planProv), planLabel, planEffort].filter(Boolean).join(" · ");
  const buildTip = [providerDisplayName(buildProv), buildLabel, buildEffort].filter(Boolean).join(" · ");
  const handoffLabel = handoff === "active"
    ? say("Hand-off", "Traspaso")
    : handoff === "done"
      ? say("Hand-off", "Traspaso")
      : handoff === "failed"
        ? say("Stopped", "Detenido")
        : say("Hand-off", "Traspaso");

  const signature = [
    planStatus, buildStatus, handoff, isActive ? "1" : "0",
    planProv, planLabel, planEffort,
    buildProv, buildLabel, buildEffort,
    run.status, getLang(),
  ].join("|");

  const html = `<div class="vc-pair-stepper" role="region" aria-label="${esc(say("Plan to build hand-off", "Traspaso de plan a construcción"))}" data-testid="pair-stepper" data-handoff="${handoff}" data-active="${isActive}" data-plan-status="${planStatus}" data-build-status="${buildStatus}">
    ${isActive ? '<span class="vc-run-sheen" aria-hidden="true"></span>' : ""}
    <div class="vc-step-stage" data-stage="plan" data-status="${planStatus}">
      <div class="vc-step-head">
        <span class="vc-step-ind is-${planStatus}" aria-hidden="true">${statusGlyphSvg(planStatus, planSettled)}</span>
        <span class="vc-step-role">${esc(say("Plan", "Plan"))}</span>
        <span class="vc-step-state">${esc(planStateText)}</span>
      </div>
      <div class="vc-step-model" title="${esc(planTip)}">
        <span class="vc-step-brand">${brandIcon(planProv || "model", 16, "model")}</span>
        <span class="vc-step-name ell">${esc(planLabel)}</span>
        ${planEffort ? `<span class="vc-step-effort">${esc(planEffort)}</span>` : ""}
      </div>
    </div>
    <div class="vc-step-handoff is-${handoff}" aria-hidden="true">
      <span class="vc-handoff-label">${esc(handoffLabel)}</span>
      <div class="vc-handoff-track">
        <span class="vc-handoff-rail"></span>
        ${handoff === "active" ? `<span class="vc-handoff-pulse"></span>` : ""}
        <span class="vc-handoff-arrow">${icon("chevr", 12)}</span>
      </div>
    </div>
    <div class="vc-step-stage" data-stage="build" data-status="${buildStatus}">
      <div class="vc-step-head">
        <span class="vc-step-ind is-${buildStatus}" aria-hidden="true">${statusGlyphSvg(buildStatus, buildSettled)}</span>
        <span class="vc-step-role">${esc(say("Build", "Construir"))}</span>
        <span class="vc-step-state">${esc(buildStateText)}</span>
      </div>
      <div class="vc-step-model" title="${esc(buildTip)}">
        <span class="vc-step-brand">${brandIcon(buildProv || "model", 16, "model")}</span>
        <span class="vc-step-name ell">${esc(buildLabel)}</span>
        ${buildEffort ? `<span class="vc-step-effort">${esc(buildEffort)}</span>` : ""}
      </div>
    </div>
  </div>`;

  return { signature, planStatus, buildStatus, html };
}

/* ---------- Tidy Guided Slash-Command Pill & Auto-Folding Long User Bubbles ---------- */
const expandedUserBubbles = new Set<string>();
const LONG_USER_CHAR_LIMIT = 420;
const LONG_USER_NEWLINE_LIMIT = 6;

export interface GuidedCommandPill {
  command: string;
  label: string;
  instructions: string;
}

export function parseGuidedCommandMessage(content?: string | null): GuidedCommandPill | null {
  const raw = (content ?? "").trimStart();
  const match = /^\[guided:(\/[a-z0-9-]+)\|([^\]]+)\](?:\r?\n([\s\S]*))?$/i.exec(raw);
  if (!match) return null;
  const command = match[1].trim();
  const label = match[2].trim();
  if (!command || !label) return null;
  return {
    command,
    label,
    instructions: (match[3] ?? "").trim(),
  };
}

function guidedCommandIcon(command: string): string {
  const low = command.toLowerCase();
  if (low.includes("mcp") || low.includes("connect")) return "plug";
  if (low.includes("plugin")) return "grid";
  if (low.includes("skill") || low.includes("learn")) return "book";
  if (low.includes("agent")) return "hive";
  if (low.includes("sched") || low.includes("auto")) return "clock";
  if (low.includes("fork") || low.includes("review") || low.includes("handoff")) return "branch";
  if (low.includes("brief") || low.includes("grill")) return "layers";
  return "term";
}

export function isLongUserMessage(content?: string | null): boolean {
  const text = (content ?? "").trim();
  if (!text) return false;
  if (text.length > LONG_USER_CHAR_LIMIT) return true;
  const newlines = text.match(/\r\n|\r|\n/g);
  return (newlines?.length ?? 0) >= LONG_USER_NEWLINE_LIMIT;
}

function userBubbleKeys(m: Message): { key: string; alt: string } {
  const tid = m.threadId ?? state.threadId ?? "";
  const content = m.content ?? "";
  const idPart = m.id || m.createdAt || content.slice(0, 48);
  const key = `${tid}:${idPart}`;
  const alt = `${tid}:txt:${content.length}:${content.slice(0, 64)}`;
  return { key, alt };
}

export function userBubbleHtml(m: Message, bodyHtml: string): string {
  const guided = parseGuidedCommandMessage(m.content);
  if (guided) {
    const { key, alt } = userBubbleKeys(m);
    const hasDetails = guided.instructions.length > 0;
    const expanded = hasDetails && (expandedUserBubbles.has(key) || expandedUserBubbles.has(alt));
    const toggleLabel = expanded ? say("Hide details", "Ocultar detalles") : say("Details", "Detalles");
    const detailsHtml = hasDetails
      ? `<div class="user-bubble-content vc-guided-details"${expanded ? "" : " hidden"}>${esc(guided.instructions)}</div>`
      : "";
    const toggleBtn = hasDetails
      ? `<button type="button" class="user-fold-btn vc-guided-toggle" data-testid="guided-pill-toggle" data-act="toggle-user-bubble" data-fold-key="${esc(key)}" data-fold-alt="${esc(alt)}" aria-expanded="${expanded ? "true" : "false"}"><span>${esc(toggleLabel)}</span>${icon("chev", 13, "user-fold-chev")}</button>`
      : "";
    return `<div class="user-turn is-guided${hasDetails ? " is-foldable" : ""}" data-testid="guided-command-turn" data-fold-mode="guided" data-fold-key="${esc(key)}" data-fold-alt="${esc(alt)}" data-expanded="${expanded ? "true" : "false"}"><div class="user-bubble is-guided${hasDetails ? ` is-foldable ${expanded ? "is-expanded" : "is-collapsed"}` : ""}" data-testid="guided-command-pill" data-fold-body="${esc(key)}" data-expanded="${expanded ? "true" : "false"}"><div class="vc-guided-pill-row">${icon(guidedCommandIcon(guided.command), 14, "vc-guided-ic")}<code class="vc-guided-cmd">${esc(guided.command)}</code><span class="vc-guided-sep" aria-hidden="true">·</span><span class="vc-guided-lbl">${esc(guided.label)}</span></div>${detailsHtml}</div>${toggleBtn}</div>`;
  }
  if (!isLongUserMessage(m.content)) {
    return `<div class="user-turn"><div class="user-bubble">${bodyHtml}</div></div>`;
  }
  const { key, alt } = userBubbleKeys(m);
  const expanded = expandedUserBubbles.has(key) || expandedUserBubbles.has(alt);
  const label = expanded ? say("Collapse", "Contraer") : say("Show full message", "Ver mensaje completo");
  return `<div class="user-turn is-foldable" data-testid="foldable-user-turn" data-fold-key="${esc(key)}" data-fold-alt="${esc(alt)}" data-expanded="${expanded ? "true" : "false"}"><div class="user-bubble is-foldable ${expanded ? "is-expanded" : "is-collapsed"}" data-fold-body="${esc(key)}" data-expanded="${expanded ? "true" : "false"}"><div class="user-bubble-content">${bodyHtml}</div></div><button type="button" class="user-fold-btn" data-testid="user-fold-toggle" data-act="toggle-user-bubble" data-fold-key="${esc(key)}" data-fold-alt="${esc(alt)}" aria-expanded="${expanded ? "true" : "false"}"><span>${esc(label)}</span>${icon("chev", 13, "user-fold-chev")}</button></div>`;
}

function isMotionReduced(): boolean {
  return document.documentElement.dataset.vcMotion === "reduced"
    || !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

export function toggleUserBubble(turn: HTMLElement): void {
  const key = turn.dataset.foldKey ?? "";
  const alt = turn.dataset.foldAlt ?? "";
  const guided = turn.dataset.foldMode === "guided";
  const bubble = turn.querySelector<HTMLElement>(".user-bubble.is-foldable");
  const content = bubble?.querySelector<HTMLElement>(".user-bubble-content") ?? null;
  const btn = turn.querySelector<HTMLButtonElement>(".user-fold-btn");
  if (!bubble || !btn) return;

  const next = turn.dataset.expanded !== "true";
  if (next) {
    if (key) expandedUserBubbles.add(key);
    if (alt) expandedUserBubbles.add(alt);
  } else {
    if (key) expandedUserBubbles.delete(key);
    if (alt) expandedUserBubbles.delete(alt);
  }

  const fromH = content && !content.hidden ? content.getBoundingClientRect().height : 0;
  if (!next && content) content.scrollTop = 0;

  turn.dataset.expanded = String(next);
  bubble.dataset.expanded = String(next);
  bubble.classList.toggle("is-expanded", next);
  bubble.classList.toggle("is-collapsed", !next);
  btn.setAttribute("aria-expanded", String(next));
  const labelEl = btn.querySelector("span");
  if (labelEl) {
    labelEl.textContent = guided
      ? (next ? say("Hide details", "Ocultar detalles") : say("Details", "Detalles"))
      : (next ? say("Collapse", "Contraer") : say("Show full message", "Ver mensaje completo"));
  }

  if (guided && content) {
    content.hidden = !next;
    if (next && !isMotionReduced() && typeof content.animate === "function") {
      const toH = content.getBoundingClientRect().height;
      if (toH > 2) {
        for (const anim of content.getAnimations()) anim.cancel();
        content.animate(
          [
            { height: "0px", opacity: 0, overflow: "hidden" },
            { height: `${toH}px`, opacity: 1, overflow: "hidden" },
          ],
          { duration: 190, easing: "cubic-bezier(0.22, 1.18, 0.36, 1)" },
        );
      }
    }
    return;
  }

  if (content && !isMotionReduced() && typeof content.animate === "function") {
    const toH = content.getBoundingClientRect().height;
    if (Math.abs(toH - fromH) > 2) {
      for (const anim of content.getAnimations()) anim.cancel();
      content.animate(
        [
          { height: `${fromH}px`, overflow: "hidden" },
          { height: `${toH}px`, overflow: "hidden" },
        ],
        { duration: 210, easing: "cubic-bezier(0.22, 1.18, 0.36, 1)" },
      );
    }
  }
}

export function handleUserBubbleClick(event: MouseEvent): void {
  if (event.defaultPrevented || event.button !== 0) return;
  const target = event.target as Element | null;
  const bubble = target?.closest<HTMLElement>("#thread-col .user-bubble.is-foldable");
  if (!bubble) return;
  if (target?.closest("a, button, input, textarea, select, summary, details, .thread-media, .thread-result")) return;
  if (window.getSelection()?.toString()) return;
  const content = bubble.querySelector<HTMLElement>(".user-bubble-content");
  if (content && content.scrollHeight > content.clientHeight) {
    const rect = content.getBoundingClientRect();
    if (event.clientX > rect.left + content.clientWidth) return;
  }
  const turn = bubble.closest<HTMLElement>(".user-turn.is-foldable");
  if (turn) toggleUserBubble(turn);
}
