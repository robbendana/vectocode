import { spokenField } from "./field-mic";
import { acts } from "./actions";
import { ApiError, get, post } from "./api";
import { loadArtifacts, refreshMessages } from "./data";
import { $, $$, esc, icon } from "./dom";
import { focusGuard } from "./guard";
import { stopMic, toggleMic } from "./mic";
import { ox } from "./outputs";
import { createComment, drafts, inChat, loadComments, removeComment, rv, sendBatch, updateComment } from "./review";
import { activeProject, activeThread, inProject, on, state, toast } from "./state";
import type { Artifact, ReviewAnchor, ReviewComment } from "./types";
import { voice } from "./voice";
import { bindVoiceReview, canVoiceNote, captureVoiceNote, cancelVoiceNote, finishVoiceNote,
  stopVoiceReview, suspendVoiceReview, syncVoiceReview, voiceNoteActive, type ReviewVoiceTarget } from "./review-voice";
import "./review-board.css";

export const boardKinds: Record<string, string> = {
  text: "Text", code: "Code", picture: "Image", pages: "Document", slides: "Slide deck", video: "Video", audio: "Audio",
};
const nameOf = (kind: string) => boardKinds[kind] ?? ({html:"Web preview", markdown:"Markdown", image:"Image"} as Record<string,string>)[kind] ?? "Document";
const verdicts: Record<string,string> = {pending:"In review", approved:"Approved", rejected:"Rejected", changes_requested:"Changes requested"};
const editable = (a: Artifact) => ["markdown","code","html","text","doc","spec"].includes(a.kind) && !a.previewUrl;
const paged = (kind: string) => kind === "pages" || kind === "slides";
const timed = (kind: string) => kind === "audio" || kind === "video";
const hasPicture = (kind:string) => paged(kind) || ["picture","image","video","html"].includes(kind);
const numberOf = (a:Artifact) => a.version ?? 1;
const mediaUrl = (id:string,v:number,n:number) => `/api/artifacts/${encodeURIComponent(id)}/versions/${v}/media/${n}`;
const token = () => crypto.randomUUID();
type Version = {version:number; kind:string; title:string; source:string; worktree?:string; pageCount:number};
type Page = {title:string; kind:string; content:string; text?:string; mime?:string};
type History = {versions:Version[]; decisions:{version:number;decision:string;note:string;createdAt:string}[]};
interface Draft { id:string; body:string; anchor:ReviewAnchor; quote?:string; reply?:string; edit?:string }
interface Board {
  size?:ResizeObserver; quoteRect?:DOMRect; activeNote?:string; paused?:boolean; dialog: HTMLDialogElement; project:string; thread:string; copy:string; asset?:Artifact;
  history:History; page:number; compare:number; busy:boolean; generation:number;
  draft:Draft; creating:boolean; capturing?:string; saveError?:string; regionMode:boolean;
  selection?:{quote:string;paragraph:number}; checked:Set<string>; receipt?:string;
}
const scratch = new Map<string,Draft>();
let session:Board | undefined;
const fresh = (): Draft => ({id:token(),body:"",anchor:{}});
const scope = (b:Board) => JSON.stringify([b.project,b.thread,b.copy,b.asset?.id,b.asset?.version]);
const own = (b:Board) => session === b && state.threadId === b.thread && state.worktree === b.copy && (state.projectId ?? "") === b.project;
const find = <T extends HTMLElement = HTMLElement>(b:Board, selector:string) => $<T>(selector,b.dialog);
const notes = (b:Board) => rv.comments.filter(c => inChat(c) && c.artifactId === b.asset?.id && (c.version ?? 1) === (b.asset?.version ?? 1));
const current = (b:Board) => b.history.versions.find(v => v.version === b.asset?.version);
const count = (b:Board) => Math.max(current(b)?.pageCount ?? 1,1);
function saveDraft(b:Board) {
  if (!b.asset) return;
  if (b.draft.body.trim() || b.draft.quote || b.draft.reply || b.draft.anchor.region || b.draft.anchor.startMs!=null) scratch.set(scope(b),b.draft);
  else scratch.delete(scope(b));
}
function notify(b:Board,text:string,alert=false) {
  if (!own(b)) return;
  const el = find(b,".rb-status");
  if (el) {el.textContent=text;el.classList.toggle("error",alert);}
}
function busy(b:Board,yes:boolean) {
  b.busy=yes;
  b.dialog.setAttribute("aria-busy",String(yes));
  b.dialog.querySelectorAll<HTMLButtonElement>("button:not([data-act=board-close])").forEach(el=>{
    if (yes && !el.disabled) {el.dataset.lock="true";el.disabled=true;}
    else if (!yes && el.dataset.lock) {delete el.dataset.lock;el.disabled=false;}
  });
  const field=find<HTMLTextAreaElement>(b,"#rb-body");
  if(field) field.readOnly=yes;
  if(!yes) {
    if(b.asset?.kind==="html"&&!b.creating&&!find(b,'.rb-canvas [data-current="true"] iframe')&&canVoiceNote())speakStatus(b,"Voice changes paused until the preview loads.");
    syncVoiceReview();
  }
}
async function perform(b:Board,work:()=>Promise<void>) {
  if (!own(b)||b.busy) return;
  busy(b,true);
  try {await work();}
  catch(e){
    if (!own(b)) return;
    if (e instanceof ApiError && e.status===409) {
      await Promise.all([loadComments(),loadArtifacts()]);
      notify(b,e.message + " Your text is still here. Refresh before trying again.",true);
    } else notify(b,(e as Error).message || "Could not complete this action. Try again.",true);
  } finally { if(own(b)) busy(b,false); }
}
export function boardLauncher(a:Artifact):string {
  if (a.id.startsWith("tmp-") || a.previewUrl) return `<div class="rb-launch"><button class="btn-sec" data-act="board-snapshot">${icon("monitor",14)} Capture a review frame</button></div>`;
  if (a.threadId && a.threadId !== state.threadId) return "";
  return `<div class="rb-launch"><button class="btn-sec" data-act="board-open" data-id="${esc(a.id)}">${icon("comment",14)} Open review board</button>${a.threadId===state.threadId?`<button type="button" class="wb-btn" data-act="copy-review-link" data-id="${esc(a.id)}" title="Copy review link" aria-label="Copy review link">${icon("copy",14)}</button>`:""}<span>${editable(a)?"Edit a copy":"View only"}</span></div>`;
}

function heading(b:Board) {
  const a=b.asset;
  return `<header class="rb-head"><div class="rb-title">${icon("layers",20)}
    <div><h2 id="rb-title" translate="no">${esc(a?.title ?? "New review copy")}</h2>
    <small translate="no">${esc(activeProject()?.name ?? "No project")} / ${esc(activeThread()?.title)} <span class="rb-checkout">${icon("branch",13)} ${esc(b.copy)}</span></small></div></div>
    <div class="rb-row">${a?`<span class="rb-verdict">${esc(verdicts[a.status??"pending"])} · v${numberOf(a)}</span>`:""}
    ${a&&!b.creating?`<div class="rb-decision">${decisions(a)}</div>`:""}
    <button class="rb-quiet rb-icon" data-act="board-close" aria-label="Close review board" title="Close review board (Esc)">${icon("x",18)}</button></div></header>`;
}
function footer() {
  return `<div class="rb-status" role="status" aria-live="polite">Saved drafts are private. Select the comments to send to this chat.</div>`;
}
function close(b:Board) {
  if(session!==b)return;
  saveDraft(b); cancelVoiceNote(); stopVoiceReview(); stopMic(true); b.generation++;
  b.size?.disconnect();session=undefined;
  b.dialog.close(); b.dialog.remove();
}
function agentMessages() {return state.messages.filter(m=>m.role==="assistant" && m.content.trim()).slice(-24).reverse();}
function form(b:Board,mode:"new"|"edit"|"agent"|"file") {
  b.creating=true;b.size?.disconnect();cancelVoiceNote();syncVoiceReview();
  const a=b.asset, options=agentMessages();
  const title=a?.title ?? "";
  const kind=mode==="edit" ? (a?.kind==="code"?"code":a?.kind==="html"?"html":a?.kind==="text"?"text":"markdown") : "text";
  b.dialog.innerHTML=heading(b)+`<div class="rb-form">
    <div><h3>${a?`Create version ${numberOf(a)+1}`:"Add a deliverable"}</h3>
    <p>${a?"The previous version and its comments stay available.":"Choose the item you want to review in this conversation."}</p></div>
    <label>Title<input class="field" id="rb-title-input" maxlength="180" value="${esc(title)}" placeholder="Checkout · payment step"></label>
    <label>Source<select id="rb-source" class="field">
      <option value="file" ${mode==="new"||mode==="file"?"selected":""}>File or window capture</option>
      <option value="text" ${mode==="edit"?"selected":""}>Text, Markdown or code</option>
      <option value="agent" ${mode==="agent"?"selected":""} ${options.length?"":"disabled"}>Assistant reply in this chat</option></select></label>
    <div data-source="file"><div class="rb-filebox"><label>Choose a local file<input id="rb-file" type="file" accept=".pdf,.docx,.pptx,.odt,.odp,.png,.jpg,.jpeg,.webp,.gif,.avif,.mp4,.webm,.mp3,.wav,.ogg,.flac,.m4a,.md,.txt,.ts,.tsx,.js,.css,.py,.rs,.html,.json,.csv"></label>
      <button class="btn-sec" data-act="board-capture">${icon("monitor",15)} Capture a window</button></div>
      <p>Up to 24 MiB. Audio, video, images and one-frame screenshots are view only. Document and slide conversion requires local rendering tools.</p>
      <div id="rb-capture"></div><p>Check for private information first. A window capture stores the entire frame. No audio is recorded.</p></div>
    <div data-source="text"><label>Format<select id="rb-kind" class="field">${["text","markdown","code","html"].map(k=>`<option value="${k}" ${k===kind?"selected":""}>${nameOf(k)}</option>`).join("")}</select></label>
    ${spokenField("Review copy", `<textarea id="rb-text" class="field" rows="10" spellcheck="false">${esc(mode==="edit"?a?.content:"")}</textarea>`, { id: "rb-text", local: true })}</div>
    <div data-source="agent"><label>Assistant reply<select id="rb-agent" class="field">${options.map(m=>`<option value="${esc(m.id)}">${esc(m.content.slice(0,80))}</option>`).join("")}</select></label><pre id="rb-agent-view"></pre></div>
    <div class="rb-row rb-end"><button data-act="board-cancel">Cancel</button><button class="btn-cta" data-act="board-import">${a?"Save new version":"Save review copy"}</button></div>
    </div>`+footer();
  updateForm(b);
  find(b,"#rb-title-input")?.focus();
}
function updateForm(b:Board) {
  const source=find<HTMLSelectElement>(b,"#rb-source")?.value;
  for(const el of $$("[data-source]",b.dialog)) el.hidden=el.dataset.source!==source;
  const agent=find(b,"#rb-agent-view");
  if(agent) agent.textContent=agentMessages().find(m=>m.id===find<HTMLSelectElement>(b,"#rb-agent")?.value)?.content ?? "";
}
async function capture(b:Board) {
  if (!navigator.mediaDevices?.getDisplayMedia) throw new Error("Window capture is unavailable. Import a screenshot from this device.");
  notify(b,"Choose a window. Only one frame is kept for your review.");
  const stream=await navigator.mediaDevices.getDisplayMedia({video:true,audio:false});
  try {
    if(!own(b)) return;
    const video=document.createElement("video");
    video.srcObject=stream; video.muted=true;
    await Promise.race([video.play(),new Promise((_,reject)=>setTimeout(()=>reject(new Error("Capture timed out. Try a screenshot.")),4000))]);
    if(!own(b)||!b.creating)return;
    const canvas=document.createElement("canvas");
    canvas.width=video.videoWidth;canvas.height=video.videoHeight;
    if(!canvas.width||!canvas.height||canvas.width*canvas.height>20_000_000) throw new Error("Choose a smaller window.");
    canvas.getContext("2d")!.drawImage(video,0,0);
    b.capturing=canvas.toDataURL("image/png");
    find<HTMLInputElement>(b,"#rb-file")!.value="";
    find(b,"#rb-capture")!.innerHTML=`<img alt="Review the captured frame before saving" src="${b.capturing}">`;
    const title=find<HTMLInputElement>(b,"#rb-title-input")!; if(!title.value) title.value="Window capture";
    notify(b,"Capture stopped. Check this frame before saving.");
  } finally { for(const track of stream.getTracks())track.stop(); }
}
async function importCopy(b:Board) {
  const a=b.asset, source=find<HTMLSelectElement>(b,"#rb-source")!.value;
  const title=find<HTMLInputElement>(b,"#rb-title-input")!.value.trim();
  if(!title) throw new Error("Give this copy a title.");
  const data:Record<string,unknown>={title,projectId:b.project,threadId:b.thread,worktree:b.copy,
    artifactId:a?.id,expectedVersion:a?numberOf(a):undefined,expectedStatus:a?.status};
  if(source==="agent"){
    data.kind="markdown"; data.sourceMessageId=find<HTMLSelectElement>(b,"#rb-agent")!.value;
  } else if(source==="text") {
    data.kind=find<HTMLSelectElement>(b,"#rb-kind")!.value;
    data.content=find<HTMLTextAreaElement>(b,"#rb-text")!.value;
  } else if(b.capturing){data.kind="picture";data.dataUrl=b.capturing;}
  else {
    const file=find<HTMLInputElement>(b,"#rb-file")!.files?.[0];
    if(!file||file.size>24*1024*1024)throw new Error("Choose one local file up to 24 MiB.");
    const ext=file.name.split(".").pop()?.toLowerCase()??"";
    if(["txt","md","js","ts","tsx","py","rs","json","html","css","csv"].includes(ext)){
      data.kind=ext==="md"?"markdown":ext==="txt"?"text":ext==="html"?"html":"code";
      data.content=await file.text();
    } else {
      data.fileName=file.name;
      data.kind=["docx","odt","pdf"].includes(ext)?"pages":["pptx","odp"].includes(ext)?"slides":
        file.type.startsWith("image/")?"picture":file.type.startsWith("audio/")?"audio":"video";
      data.dataUrl=await new Promise<string>((resolve,reject)=>{
        const reader=new FileReader();
        reader.onload=()=>resolve(String(reader.result));
        reader.onerror=()=>reject(new Error("Unable to read this file."));
        reader.readAsDataURL(file);
      });
    }
  }
  if(!own(b)||!b.creating)return;
  notify(b,"Preparing a private review copy…");
  const r=await post<{artifact:Artifact}>("/api/review/assets",data);
  if(!own(b))return;
  saveDraft(b);b.capturing=undefined;b.asset=r.artifact; b.page=1;b.compare=0;b.draft=fresh();b.checked.clear();b.creating=false;
  ox.selId=r.artifact.id;ox.tmp=null;ox.filter="all";
  await loadArtifacts();
  if(own(b))await restore(b);
}
const clock = (ms:number) => `${Math.floor(ms/60000)}:${String(Math.floor(ms/1000)%60).padStart(2,"0")}.${String(ms%1000).padStart(3,"0")}`;
function label(anchor:ReviewAnchor,kind:string):string {
  const parts:string[]=[];
  if (anchor.page) parts.push(`${kind==="slides"?"Slide":"Page"} ${anchor.page}`);
  if (anchor.paragraph) parts.push(`${kind==="code"?"Line":"Paragraph"} ${anchor.paragraph}`);
  if (anchor.startMs!=null) parts.push(clock(anchor.startMs)+(anchor.endMs!=null?` – ${clock(anchor.endMs)}`:""));
  if (anchor.region) parts.push(anchor.region[2]<=2&&anchor.region[3]<=2?"Point":"Marked area");
  return parts.join(" / ") || "Whole item";
}
function pinNumber(b:Board,c?:ReviewComment) {
  const rows=notes(b);
  const pins=rows.filter(row=>(row.anchor?.region||row.pinNumber)&&!row.replyTo);
  if(!c)return Math.max(0,...pins.map((row,index)=>row.pinNumber??index+1))+1;
  const pinID=c.replyTo??c.id;
  const i=pins.findIndex(p=>p.id===pinID);
  return i===-1?0:pins[i].pinNumber??i+1;
}
function pinTarget(b:Board) {
  const matching=notes(b).find(c=>c.id===(b.draft.edit??b.draft.reply??b.activeNote));
  const n=pinNumber(b,matching),a=b.draft.anchor;
  return [a.region&&n?"Pin "+n:"",label(a,b.asset!.kind)].filter(Boolean).join(" · ");
}
function markers(b:Board) {
  const host=find(b,".rb-marks"); if(!host)return;
  const dots=notes(b).filter(c=>!c.replyTo&&c.anchor?.region&&(!c.anchor.page||c.anchor.page===b.page));
  const dot=(region:number[],n:number,id:string,description:string,selected:boolean)=>{
    const [x,y,w,h]=region;
    const point=w<=2&&h<=2;
    const left=Math.max(1.4,Math.min(98.6,point?x+w/2:x)),top=Math.max(2,Math.min(98,point?y+h/2:y));
    const shift=point?(left<7?32:-32):0;
    const location=point?`<span aria-hidden="true" class="rb-point ${shift<0?"before":"after"}" style="left:${x+w/2}%;top:${y+h/2}%"></span>`:"";
    return `${location}<button class="rb-dot ${selected?"selected":""} ${id?"":"pending"}" data-act="board-pin" data-id="${esc(id)}" style="left:clamp(18px,calc(${left}% + ${shift}px),calc(100% - 18px));top:clamp(18px,${top}%,calc(100% - 18px))" aria-pressed="${selected}" title="${esc(description)}" aria-label="Pin ${n} · ${esc(description)}">${n}</button>`;
  };
  host.innerHTML=dots.map(c=>dot(c.anchor!.region!,pinNumber(b,c),c.id,c.body,b.activeNote===c.id)).join("");
  const a=b.draft.anchor;
  if(a.region&&!b.draft.reply&&!b.draft.edit&&!b.activeNote&&(!a.page||a.page===b.page)){
    host.innerHTML+=dot(a.region,pinNumber(b),"","New note",true);
  }
}
const isCurrent = (b:Board) => !current(b)?.worktree || current(b)?.worktree === b.copy;
function railState(b:Board,view:"open"|"closed"|"menu") {
  const root=b.dialog;
  root.dataset.rbRail=view;
  const toggle=find(b,"[data-act=board-comments]");
  const menu=find(b,"[data-act=board-all-comments]");
  toggle?.setAttribute("aria-expanded",String(view==="open"));
  menu?.setAttribute("aria-expanded",String(view==="menu"));
  for(const el of [toggle,menu]){
    if(!el)continue;
    el.title=el===menu?(view==="menu"?"Close comment list":"Show all comments"):
      view==="open"?"Hide comments":"Open comments";
    el.setAttribute("aria-label",el.title);
  }
}
function revealRail(b:Board) {
  const d=b.draft;
  if(b.dialog.dataset.rbRail==="closed"&&!d.reply&&!d.edit&&!b.activeNote&&(d.anchor.region||d.quote))return;
  hideFloating(b);
  railState(b,"open");
}
function bindRail(b:Board) {
  b.dialog.addEventListener("change",event=>{
    const el=event.target as HTMLSelectElement;
    if(el.id!=="rb-filter")return;
    b.dialog.dataset.rbFilter=el.value;
    drawNotes(b);
    find(b,"#rb-filter")?.focus({preventScroll:true});
  });
  b.dialog.addEventListener("click",event=>{
    if(b.dialog.dataset.rbRail!=="menu" || (event.target as Element).closest(".rb-aside,.rb-comments-toggle"))return;
    railState(b,"closed");
  },true);
  b.dialog.addEventListener("keydown",event=>{
    if(event.key==="Escape"&&b.dialog.dataset.rbRail==="menu"){
      event.preventDefault();event.stopPropagation();
      railState(b,"closed");
      find(b,"[data-act=board-all-comments]")?.focus();
    }
    if((event.metaKey||event.ctrlKey)&&event.key==="Enter"&&(event.target as HTMLElement).id==="rb-body"){
      event.preventDefault();find(b,"[data-act=board-save]")?.click();
    }
  },true);
}
function controls(b:Board) {
  const a=b.asset!, n=numberOf(a);
  const earlier=b.history.versions.filter(v=>v.version<n);
  const closed=b.dialog.dataset.rbRail==="closed";
  return `<div class="rb-tools"><div class="rb-row">
    ${paged(a.kind)?`<div class="rb-pager"><span class="rb-kind" title="Notes stay with the review copy. The original file is unchanged.">View only</span>
      <button class="rb-icon" data-act="board-page" data-step="-1" aria-label="Previous page" title="Previous page">${icon("back",16)}</button>
      <label>${a.kind==="slides"?"Slide":"Page"} <input id="rb-page" type="number" value="${b.page}" min="1" max="${count(b)}" step="1"> of ${count(b)}</label>
      <button class="rb-icon" data-act="board-page" data-step="1" aria-label="Next page" title="Next page">${icon("forward",16)}</button></div>`:`<span class="rb-kind">${esc(nameOf(a.kind))} · ${editable(a)?"Editable copy":"View only"}</span>`}
    ${hasPicture(a.kind)?`<button data-act="board-region" aria-pressed="${b.regionMode}" title="Click a point, drag over an area or press Enter to pin the center"><span class="rb-plus-dot" aria-hidden="true">${icon("plus",13)}</span> Place pin</button>`:""}
    ${timed(a.kind)?`<button data-act="board-time" title="Comment at the current time">${icon("clock",16)} Mark time</button><button data-act="board-end">End range</button>`:""}
    ${!timed(a.kind)&&(!hasPicture(a.kind)||paged(a.kind))?`<button data-act="board-quote" title="Comment on selected text (Ctrl+Alt+M)">${icon("comment",16)} Quote selection</button>`:""}
    </div><div class="rb-row rb-versions">
    ${earlier.length?`<label>Compare <select id="rb-compare" aria-label="Compare with"><option value="0">Off</option>${earlier.map(v=>`<option title="${esc(v.source)}" value="${v.version}" ${b.compare===v.version?"selected":""}>v${v.version}</option>`).join("")}</select></label>`:""}
    <button class="rb-icon" data-act="board-refresh" aria-label="Refresh" title="Refresh version and comments">${icon("refresh",16)}</button>
    ${editable(a)?`<button class="rb-icon" data-act="board-edit" aria-label="Edit copy" title="Edit a copy">${icon("edit",16)}</button>`:""}
    <button class="rb-icon" data-act="board-revise" aria-label="New version" title="Add a new version">${icon("compose",17)}</button>
    <div class="rb-comments-toggle"><button class="rb-icon" data-act="board-comments" aria-controls="rb-feedback" aria-expanded="${!closed}" title="${closed?"Open comments":"Hide comments"}" aria-label="${closed?"Open comments":"Hide comments"}">${icon("comment",17)}</button>
    <button class="rb-icon" data-act="board-all-comments" aria-label="Show all comments" title="Show all comments" aria-expanded="false" aria-controls="rb-feedback">${icon("chev",14)}</button></div>
    </div></div>`;
}
function textContent(text:string,code=false,editableTarget=true) {
  const rows=text.split(/\r?\n/);
  if(rows.length>4000) return `<pre class="rb-text" ${editableTarget?"data-rb-text":""}>${esc(text)}</pre>`;
  return `<div class="rb-text ${code?"rb-code":""}" ${editableTarget?'data-rb-text tabindex="0"':""} translate="no">${rows.map((s,i)=>`<div data-rb-line="${i+1}">${esc(s)||"<br>"}</div>`).join("")}</div>`;
}
function renderAsset(b:Board,p:Page,v:number,active:boolean) {
  const a=b.asset!,kind=p.kind,src=mediaUrl(a.id,v,b.page);
  const title=esc(p.title);
  let body="";
  if(kind==="audio")body=`<div class="rb-audio">${icon("wave",34)}<strong>${title}</strong><audio controls preload="metadata" src="${src}"></audio></div>`;
  else if(kind==="video") body=`<video controls playsinline preload="metadata" src="${src}"></video>`;
  else if(paged(kind)||kind==="picture") body=p.mime?`<img alt="${title}" draggable="false" src="${src}">`:`<p>This version has no matching page. Select another page.</p>`;
  else if(kind==="image") body=/^data:image\/(png|jpeg|webp|gif|avif);base64,/i.test(p.content)?`<img alt="${title}" draggable="false" src="${esc(p.content)}">`:"<p>Import a local image to review this source.</p>";
  else if(kind==="html"){
    const source=`<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'none'; base-uri 'none'"><style>body{background:#fff;color:#151515}</style>${p.content}`;
    body=`<iframe sandbox title="${title}" referrerpolicy="no-referrer" srcdoc="${esc(source)}"></iframe>`;
  } else body=textContent(p.content,kind==="code",active);
  if(hasPicture(kind))body=`<div class="rb-media${kind==="html"?" rb-web":""}">${body}${active?`<div class="rb-hit" aria-hidden="true"><div class="rb-rect" hidden></div></div><div class="rb-marks"></div>`:""}</div>`;
  if(p.text) body+=`<details class="rb-extract" open><summary>Text on this ${kind==="slides"?"slide":"page"}</summary>${textContent(p.text,false,active)}</details>`;
  return `<article class="rb-asset" data-current="${active}"><div class="rb-caption">v${v} · ${active?"Current":"Previous"} <span>${esc(p.title)}</span></div>${body}</article>`;
}
// Keep review locations stable when the comments rail changes the available
// space. The mockup is always laid out at 1280 × 720 before it is scaled.
function sizePreview(b:Board) {
  if(!own(b))return;
  for(const el of $$(".rb-web",b.dialog)) {
    const frame=$<HTMLIFrameElement>("iframe",el);
    if(frame)frame.style.transform=`scale(${el.getBoundingClientRect().width/1280})`;
  }
  if(find(b,".rb-float"))positionFloating(b);
}
function updateRect(b:Board) {
  markers(b);
  const el=find(b,".rb-rect"); if(!el)return;
  const r=b.draft.anchor.region;
  el.hidden=!r||r[2]<=2&&r[3]<=2||!!b.draft.anchor.page&&b.draft.anchor.page!==b.page;
  if(r) Object.assign(el.style,{left:r[0]+"%",top:r[1]+"%",width:r[2]+"%",height:r[3]+"%"});
}
const player = (b:Board) => find<HTMLMediaElement>(b,'[data-current="true"] audio, [data-current="true"] video');
function updateTimeline(b:Board) {
  const media=player(b);if(!media)return;
  const start=b.draft.anchor.startMs;
  if(start!=null && Number.isFinite(media.duration)){media.pause();media.currentTime=start/1000;}
}
async function preview(b:Board) {
  const a=b.asset!, v=numberOf(a), position=b.page, generation=++b.generation;
  const load=async(n:number):Promise<Page>=>{
    if(n===v&&!b.history.versions.some(x=>x.version===v))return {kind:a.kind,title:a.title,content:a.content??""};
    return get<Page>(`/api/artifacts/${encodeURIComponent(a.id)}/versions/${n}/pages/${position}`);
  };
  const visible=b.compare?[b.compare,v]:[v];
  const pages=await Promise.all(visible.map(load));
  if(!own(b)||generation!==b.generation||b.creating)return;
  const canvas=find(b,".rb-canvas")!;
  canvas.classList.toggle("rb-side",visible.length>1);
  canvas.innerHTML=pages.map((p,i)=>renderAsset(b,p,visible[i],visible[i]===v)).join("");
  b.size?.disconnect();
  b.size=new ResizeObserver(()=>sizePreview(b));
  b.size.observe(canvas);
  sizePreview(b);
  updateRect(b);updateTimeline(b);
  if(!b.dialog.contains(document.activeElement)||document.activeElement===b.dialog)(find(b,"[data-rb-text]")??find(b,"[data-act=board-close]"))?.focus({preventScroll:true});
}
function noteList(b:Board) {
  const rows=notes(b), a=b.asset!;
  const previous=rv.comments.filter(c=>inChat(c)&&c.artifactId===a.id&&c.version!==numberOf(a));
  const focus=b.dialog.dataset.rbRail==="menu"?undefined:rows.find(c=>c.id===b.activeNote);
  const filter=b.dialog.dataset.rbFilter??"all";
  const filtered=focus?rows.filter(c=>c.id===focus.id||c.replyTo===focus.id):
    rows.filter(c=>filter==="all"||c.status===filter);
  const jump=(c:ReviewComment,n:number)=>n?`Show pin ${n}`:label(c.anchor??{},a.kind);
  const row=(c:ReviewComment)=>{
    const parent=rows.find(x=>x.id===c.replyTo);
    const n=parent&&focus?0:pinNumber(b,c);
    const key=esc(c.id);
    const selected=focus?.id===c.id;
    const status=c.status==="draft"?"Draft":c.status==="resolved"?"Resolved":"Sent";
    const target=c.anchor?.page?`${a.kind==="slides"?"Slide":"Page"} ${c.anchor.page}`:
      c.anchor?.region?(c.anchor.region[2]<=2&&c.anchor.region[3]<=2?"Point":"Area"):
      c.viewport??label(c.anchor??{},a.kind);
    const control=(action:string,title:string,glyph:string)=>`<button class="rb-icon" data-act="${action}" data-id="${key}" aria-label="${title}" title="${title}">${icon(glyph,16)}</button>`;
    return `<article class="rb-note ${selected?"selected":""} ${parent?"rb-reply":""}" data-note="${key}">
      <div class="rb-address">${n?`<button class="rb-pin-number" data-act="board-jump" data-id="${key}" aria-label="Show pin ${n}" title="Show pin ${n}">${n}</button>`:icon(parent?"comment":"bookmark",16)}</div>
      <div class="rb-comment">
        <div class="rb-note-meta">${n||parent&&focus?`<span class="rb-jump">${esc(parent?"Reply":target)}</span>`:
          `<button class="rb-jump" data-act="board-jump" data-id="${key}" title="${esc(jump(c,n))}">${esc(parent?"Reply":target)}</button>`}
          ${selected&&c.status==="resolved"?"":`<span class="rb-note-state">${c.status==="resolved"?icon("checkc",14):""}${status}</span>`}
          <div class="rb-actions">${control("board-reply","Reply","comment")}
          ${c.status==="draft"?control("board-change","Edit draft","edit")+control("board-delete","Remove draft","trash"):selected&&c.status==="resolved"?"":control("board-resolve",c.status==="resolved"?"Reopen note":"Resolve","checkc")}</div>
          ${c.status==="draft"?`<label class="rb-include" title="Include in message"><input type="checkbox" data-rb-send="${key}" ${b.checked.has(c.id)?"checked":""} aria-label="Include ${esc(c.body.slice(0,50))}"></label>`:""}</div>
        ${parent&&!focus?`<small>Reply to “${esc(parent.body.slice(0,70))}”</small>`:""}
        ${c.quoteText?`<blockquote translate="no">${esc(c.quoteText)}</blockquote>`:""}
        <p translate="no">${esc(c.body)}</p>
        ${selected&&c.status==="resolved"?`<div class="rb-resolved">${icon("checkc",16)} Resolved <button data-act="board-resolve" data-id="${key}" aria-label="Reopen note">Reopen</button></div>`:""}
      </div></article>`;
  };
  const selected=rows.filter(c=>c.status==="draft"&&b.checked.has(c.id));
  // Batch delivery is available only when the selected drafts are in view.
  const draftCount=rows.filter(c=>c.status==="draft").length;
  const deliver=draftCount>0&&filtered.some(c=>c.status==="draft")&&selected.every(c=>filtered.includes(c));
  const filters=[["all","All comments"],["draft","Drafts"],["sent","Sent"],["resolved","Resolved"]];
  return `<div class="rb-list-head">
    ${focus?`<button class="rb-icon" data-act="board-back-comments" title="All comments" aria-label="All comments">${icon("back",18)}</button>`:""}
    <h3>${focus?(pinNumber(b,focus)?"Pin "+pinNumber(b,focus):"Thread"):filters.find(([id])=>id===filter)?.[1]}<span>${focus?filtered.length>1?`${filtered.length-1} ${filtered.length===2?"reply":"replies"}`:"":filtered.length}</span></h3>
    ${!focus?`<label class="rb-filter" title="Filter comments">${icon("filter",17)}<select id="rb-filter" aria-label="Filter comments">${filters.map(([id,title])=>`<option value="${id}" ${filter===id?"selected":""}>${title}</option>`).join("")}</select></label>`:""}
    <button class="rb-icon" data-act="board-hide-comments" aria-label="Hide comment panel" title="Hide comment panel">${icon("x",17)}</button></div>
    <div class="rb-comment-list">
    ${filtered.length?filtered.map(row).join(""):`<div class="rb-empty">${icon("comment",27)}<strong>${rows.length?"No matching comments":"No comments yet"}</strong>
      <p>${rows.length?"Try a different filter.":hasPicture(a.kind)?"Choose Place pin, then click a spot or drag over an area.":timed(a.kind)?"Pause playback and mark the moment.":"Select a passage to quote or leave a note below."}</p></div>`}
    ${previous.length&&!focus?`<details><summary>Earlier notes (${previous.length})</summary>${previous.map(c=>`<p><b>v${c.version} · ${esc(c.status)}</b> ${esc(c.body)}</p>`).join("")}</details>`:""}
    ${b.history.decisions.length&&!focus?`<details><summary>Decision history</summary>${b.history.decisions.map(d=>`<p>v${d.version??"?"} · ${esc(d.decision==="pending"?"Reopened":verdicts[d.decision])} ${esc(d.note)}</p>`).join("")}</details>`:""}
    ${b.receipt?`<div class="rb-receipt"><b>Delivered to ${esc(activeThread()?.title)}</b><p>Nothing is running yet.</p><button data-act="board-draft">Prepare change request</button></div>`:"" }</div>
    ${deliver?`<div class="rb-delivery">${draftCount>1&&!focus?`<button class="rb-icon rb-link" data-act="board-select" aria-label="${selected.length?"Deselect all":"Select drafts"}" title="${selected.length?"Deselect all":"Select drafts"}">${icon(selected.length?"checkc":"layers",17)}</button>`:""}
    <button class="rb-send" data-act="board-send" ${selected.length?"":"disabled"} title="Send selected notes to ${esc(activeThread()?.title)}">${icon("arrowr",16)} Send ${selected.length||"selected"} ${selected.length===1?"note":"notes"} to chat</button></div>`:""}`;
}
function drawNotes(b:Board) {const el=find(b,".rb-notes"); if(el)el.innerHTML=noteList(b);}
function editor(b:Board) {
  const d=b.draft;
  const anchor=pinTarget(b), live=canVoiceNote();
  const chosen=anchor!=="Whole item"||d.edit||d.reply||d.quote;
  const reply=notes(b).find(x=>x.id===d.reply);
  const title=d.edit?"Edit draft":d.reply?"Reply":"New note";
  const voice=live?"Voice note":"Dictate";
  return `<div class="rb-targets">
    <label for="rb-body" class="rb-target">${icon(live?"wave":d.anchor.region?"pin":"comment",16)} ${esc(chosen?anchor:title)}</label>
    ${b.regionMode?`<details class="rb-fine"><summary aria-label="Adjust position" title="Adjust position"><svg class="i" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="7.5"/><path d="M12 2v4m0 12v4M2 12h4m12 0h4"/><circle cx="12" cy="12" r="1"/></svg></summary><div class="rb-position">${["Left","Top","Width","Height"].map((t,i)=>`<label>${t} %<input type="number" data-rb-pos="${i}" min="0" max="100" step="0.1" value="${Number((d.anchor.region?.[i]??[25,25,50,50][i]).toFixed(1))}"></label>`).join("")}</div></details>`:""}
    ${chosen?`<button class="rb-icon rb-clear" data-act="board-reset" aria-label="Clear target" title="Clear target and keep text">${icon("x",16)}</button>`:""}
    <button class="rb-icon rb-float-close" data-act="board-dismiss-float" aria-label="Close comment" title="Close comment">${icon("x",17)}</button></div>
    ${reply&&!b.activeNote?`<small>Reply to “${esc(reply.body.slice(0,100))}”</small>`:""}
    ${d.quote?`<blockquote translate="no">${esc(d.quote)}</blockquote>`:""}
    <div class="rb-composer">
      <textarea id="rb-body" rows="3" aria-label="Review note" placeholder="${d.reply?"Reply to this thread…":d.edit?"Edit your note…":"What should change here?"}" maxlength="16000" translate="no">${esc(d.body)}</textarea>
      <div class="mic-slot"></div>
      <div class="rb-row rb-note-buttons">
        <button class="rb-icon" type="button" data-note-active="false" data-act="board-mic" aria-pressed="false" data-mic aria-label="${voice}" title="${voice}">${icon("mic",18)}</button>
        ${live?`<button class="rb-icon" data-note-active="false" data-act="board-replace" aria-label="Replace draft by voice" title="Replace draft by voice">${icon("refresh",16)}</button>
        <button hidden data-note-active="true" data-act="board-finish-note">Transcribe</button>
        <button class="rb-icon" hidden data-note-active="true" data-act="board-cancel-note" title="Cancel recording" aria-label="Cancel recording">${icon("x",16)}</button>`:""}
        <button class="btn-cta" data-act="board-save" title="Save draft on this device (Ctrl or Cmd + Enter)">Save draft ${icon("check",15)}</button>
      </div></div>
    <label class="rb-agent-option" title="Save your note and add this context to the chat composer. Review before sending."><input type="checkbox" id="rb-send-agent"> Prepare for agent</label>`;
}
function hideFloating(b:Board) {
  const rail=find(b,".rb-aside");
  if(!rail)return;
  rail.classList.remove("rb-float");
  const send=find<HTMLInputElement>(b,"#rb-send-agent");
  if(send)send.checked=false;
  for(const key of ["left","top","position","bottom","right","width","max-height","height"])rail.style.removeProperty(key);
}
function positionFloating(b:Board) {
  const rail=find(b,".rb-aside");
  if(!rail || !own(b))return;
  if(b.dialog.dataset.rbRail!=="closed"||b.draft.reply||b.draft.edit)return hideFloating(b);
  const marker=find(b,".rb-rect:not([hidden])")??find(b,".rb-dot.pending");
  const dot=marker?.getBoundingClientRect();
  const cue=marker?.previousElementSibling?.classList.contains("rb-point")?marker.previousElementSibling.getBoundingClientRect():null;
  const target=dot&&cue?{left:Math.min(dot.left,cue.left),right:Math.max(dot.right,cue.right),top:Math.min(dot.top,cue.top),bottom:Math.max(dot.bottom,cue.bottom)}:
    dot??(b.draft.quote?b.quoteRect:undefined);
  if(!target)return hideFloating(b);
  const r=b.dialog.getBoundingClientRect(),gap=14;
  const width=Math.min(346,r.width-24);
  rail.classList.add("rb-float");
  Object.assign(rail.style,{position:"fixed",bottom:"auto",right:"auto",width:width+"px",height:"auto",maxHeight:Math.min(400,r.height-40)+"px"});
  const height=rail.getBoundingClientRect().height;
  const fitsRight=target.right+gap+width<r.right-gap, fitsLeft=target.left-gap-width>r.left+gap;
  const x=fitsRight?target.right+gap:fitsLeft?target.left-gap-width:Math.min(r.right-gap-width,Math.max(r.left+gap,target.left-width/2));
  let y=target.top-18;
  if(!fitsRight&&!fitsLeft)y=target.bottom+gap+height<r.bottom-gap?target.bottom+gap:target.top-gap-height;
  rail.style.left=Math.round(x)+"px";
  rail.style.top=Math.round(Math.max(r.top+gap,Math.min(y,r.bottom-gap-height)))+"px";
}
function dismissFloating(b:Board) {
  saveDraft(b);cancelVoiceNote();stopMic(true);hideFloating(b);
  find(b,".rb-dot.pending")?.focus({preventScroll:true});
  if(!b.draft.anchor.region)find(b,"[data-act=board-quote]")?.focus();
}
function stageForAgent(b:Board,c:ReviewComment) {
  const ta=$<HTMLTextAreaElement>("#prompt");
  if(!ta||ta.value.trim()||state.chips.length||!own(b)) {
    notify(b,"Your existing draft is safe. Finish it first, then open this review note.",true);
    return;
  }
  const a=b.asset!,words=c.quoteText?`\n“${c.quoteText}”`:"";
  const region=c.anchor?.region?` · ${a.kind==="html"?"1280 × 720 · ":""}x, y, width, height % ${c.anchor.region.join(", ")}`:"";
  const text=`Please revise “${a.title}” (v${numberOf(a)} · ${a.id}) in ${b.copy}.\n${label(c.anchor??{},a.kind)}${region}${words}\n${c.body}`;
  close(b);ta.value=text;ta.dispatchEvent(new Event("input",{bubbles:true}));ta.focus();
}
function drawEditor(b:Board,focus=false) {
  cancelVoiceNote();stopMic(true);
  const el=find(b,".rb-editor"); if(!el)return;
  el.innerHTML=editor(b);
  updateRect(b);syncVoiceReview();
  if(focus){
    revealRail(b);positionFloating(b);
    find(b,"#rb-body")?.focus({preventScroll:window.innerWidth>800||!!find(b,".rb-float")});
    if(find(b,".rb-float"))requestAnimationFrame(()=>{if(find(b,".rb-float"))positionFloating(b);});
  }else if(!b.draft.anchor.region&&!b.draft.quote)hideFloating(b);
}
function decisions(a:Artifact) {
  return `<div class="rb-row rb-verdicts">
    ${a.status==="pending" || !a.status?`<button data-act="board-decide" data-choice="changes_requested" title="Request changes to version ${numberOf(a)}">${icon("comment",16)} Request changes</button>
    <button data-act="board-decide" data-choice="approved" title="Review approval for version ${numberOf(a)}">${icon("check",16)} Approve v${numberOf(a)}</button>`:
    `<button data-act="board-decide" data-choice="reopen">Reopen v${numberOf(a)}</button>`}</div>
    <div class="rb-confirm" hidden></div>`;
}
function draw(b:Board) {
  b.creating=false;
  b.dialog.innerHTML=heading(b)+`<div class="rb-grid"><div class="rb-main">${controls(b)}
    <div class="rb-canvas"></div>
    </div><aside class="rb-aside" id="rb-feedback" aria-label="Feedback">
      <section class="rb-notes">${noteList(b)}</section>
      ${liveHeading(b)}
      <section class="rb-editor">${editor(b)}</section>
    </aside></div>`+footer();
  if(b.busy)busy(b,true);
  if(!isCurrent(b)){
    b.dialog.querySelectorAll<HTMLButtonElement>("button:not([data-act=board-close],[data-act=board-refresh])").forEach(el=>{delete el.dataset.lock;el.disabled=true;});
    notify(b,`This belongs to ${current(b)?.worktree}. Switch working copies to review it.`,true);
  }
}
async function restore(b:Board) {
  const a=b.asset!;
  const [history]=await Promise.all([get<History>(`/api/artifacts/${encodeURIComponent(a.id)}/versions`),loadComments()]);
  if(!own(b)||a!==b.asset)return;
  b.history=history;
  b.page=Math.min(b.page,count(b));
  if(paged(a.kind))b.draft.anchor.page??=b.page;
  if(!history.versions.some(v=>v.version===b.compare))b.compare=0;
  if(b.checked.size===0)for(const c of notes(b))if(c.status==="draft")b.checked.add(c.id);
  draw(b);
  await preview(b);
  if(own(b))syncVoiceReview();
}
function syncRegion(b:Board,enabled:boolean) {
  b.regionMode=enabled;
  if(!enabled){find(b,".rb-hit")?.removeAttribute("tabindex");find(b,".rb-hit")?.setAttribute("aria-hidden","true");}
  find(b,".rb-hit")?.classList.toggle("rb-armed",enabled);
  find(b,"[data-act=board-region]")?.setAttribute("aria-pressed",String(enabled));
}
function markTime(b:Board,end=false) {
  if(b.draft.reply||b.draft.edit)throw new Error("Clear the reply target or save the current note first.");
  const media=player(b);
  if (!media||!Number.isFinite(media.duration)) throw new Error("Load a supported recording before marking time.");
  media.pause();
  const ms=Math.round(media.currentTime*1000);
  if(end){
    if (b.draft.anchor.startMs==null||ms<=b.draft.anchor.startMs) throw new Error("Mark a start, then seek forward before setting the end.");
    b.draft.anchor.endMs=ms;
  } else {
    b.draft.anchor={startMs:ms,durationMs:Math.round(media.duration*1000)};
  }
  drawEditor(b,true);
}
function captureSelection(b:Board) {
  const selection=window.getSelection();
  if(!selection?.rangeCount||selection.isCollapsed)return;
  const r=selection.getRangeAt(0);
  const parent=(n:Node)=>n instanceof Element?n:n.parentElement;
  const host=parent(r.commonAncestorContainer)?.closest("[data-rb-text]");
  if(!host||!b.dialog.contains(host))return;
  const line=parent(r.startContainer)?.closest<HTMLElement>("[data-rb-line]")?.dataset.rbLine;
  const quote=selection.toString().trim();
  if(quote){b.quoteRect=r.getBoundingClientRect();b.selection={quote,paragraph:Number(line)||1};}
}
function quote(b:Board) {
  if(b.draft.reply||b.draft.edit)throw new Error("Clear the reply target or save the current note first.");
  captureSelection(b);
  if(b.selection&&b.draft.body.trim()&&(b.draft.quote||b.draft.anchor.region))throw new Error("Save the current note before changing the selection.");
  if(!b.selection&&b.draft.quote){drawEditor(b,true);return;}
  if(!b.selection){notify(b,"Select a passage in the current version first.",true);return;}
  if(b.selection.quote.length>5000){notify(b,"Choose a shorter passage, up to 5,000 characters.",true);return;}
  const {paragraph,quote}=b.selection;
  b.draft.anchor={paragraph,page:paged(b.asset!.kind)?b.page:undefined};
  b.activeNote=undefined;b.draft.quote=quote;
  b.selection=undefined;
  drawEditor(b,true);
}
function setRegion(b:Board,region:number[]) {
  b.activeNote=undefined;
  b.draft.anchor={...(timed(b.asset!.kind)?b.draft.anchor:{}),page:paged(b.asset!.kind)?b.page:undefined,region};
  b.draft.quote=undefined;
  updateRect(b);cancelVoiceNote();syncVoiceReview();
}
function bind(b:Board) {
  bindRail(b);
  const d=b.dialog;
  d.addEventListener("scroll",()=>{if(find(b,".rb-float"))positionFloating(b);},true);
  d.addEventListener("cancel",ev=>{
    ev.preventDefault();
    if(find(b,".rb-float")){dismissFloating(b);return;}
    const confirm=find(b,".rb-confirm");
    if(confirm&&!confirm.hidden){confirm.hidden=true;syncVoiceReview();find(b,"[data-act=board-decide]")?.focus();}
    else if(b.regionMode){syncRegion(b,false);drawEditor(b);find(b,"[data-act=board-region]")?.focus();}
    else close(b);
  });
  d.addEventListener("keydown",e=>{
    if(b.regionMode&&e.target===find(b,".rb-hit")&&["Enter"," ","ArrowUp","ArrowDown","ArrowLeft","ArrowRight"].includes(e.key)){
      e.preventDefault();
      const [x,y,w,h]=b.draft.anchor.region??[49,49,2,2];
      const step=e.shiftKey?5:1;
      const nx=Math.max(0,Math.min(100-w,x+step*(Number(e.key==="ArrowRight")-Number(e.key==="ArrowLeft"))));
      const ny=Math.max(0,Math.min(100-h,y+step*(Number(e.key==="ArrowDown")-Number(e.key==="ArrowUp"))));
      setRegion(b,[nx,ny,w,h]);drawEditor(b,e.key==="Enter"||e.key===" ");
      notify(b,`Pin ${pinNumber(b)} · ${Math.round(nx+w/2)}% across, ${Math.round(ny+h/2)}% down. Enter to write.`);
      return;
    }
    if((e.ctrlKey||e.metaKey)&&e.altKey&&e.key.toLowerCase()==="m"&&b.asset&&!b.creating){
      e.preventDefault();quote(b);
    }
  });
  d.addEventListener("input",event=>{
    const field=event.target as HTMLInputElement;
    if(field.id==="rb-body"){
      b.draft.body=field.value;saveDraft(b);syncVoiceReview();
      if(b.asset?.kind==="html"&&field.value.trim()&&canVoiceNote())speakStatus(b,"Voice changes paused while you write a note.");
    }
    if(field.dataset.rbPos!==undefined){
      const a=$$<HTMLInputElement>("[data-rb-pos]",d).map(el=>el.valueAsNumber);
      if(a.every(Number.isFinite))setRegion(b,a);
    }
  });
  d.addEventListener("change",event=>{
    const field=event.target as HTMLInputElement;
    if(field.id==="rb-source"||field.id==="rb-agent")updateForm(b);
    if(field.id==="rb-file"){
      b.capturing=undefined;
      find(b,"#rb-capture")!.innerHTML="";
      const name=field.files?.[0]?.name, title=find<HTMLInputElement>(b,"#rb-title-input")!;
      if(name&&!title.value) title.value=name;
    }
    if(field.dataset.rbSend){
      if(field.checked)b.checked.add(field.dataset.rbSend);else b.checked.delete(field.dataset.rbSend);
      const id=field.dataset.rbSend; drawNotes(b); find(b,`[data-rb-send="${CSS.escape(id)}"]`)?.focus();
    }
    if(field.id==="rb-compare"||field.id==="rb-page"){
      const old={page:b.page,compare:b.compare};
      if(field.id==="rb-page"){
        if(!field.value||!field.validity.valid){field.value=String(b.page);notify(b,"Choose a page within this document.",true);return;}
        b.page=Number(field.value);
      }else b.compare=Number(field.value);
      b.selection=undefined;
      void perform(b,async()=>{
        try {
          notify(b,"Loading the selected page…");
          await preview(b);
          if(!own(b))return;
          if (paged(b.asset!.kind)&&!b.draft.body.trim()&&!b.draft.edit&&!b.draft.reply){
            b.draft=fresh();b.draft.anchor.page=b.page;syncRegion(b,false);drawEditor(b);
          }
          notify(b,field.id==="rb-page"?"Current page ready. Earlier notes stay attached to their original pages.":b.compare?
            "Comparing versions. Add feedback to the current version on the right.":"Current version only.");
        }
        catch(e){b.page=old.page;b.compare=old.compare;field.value=String(field.id==="rb-page"?b.page:b.compare);throw e;}
      });
    }
  });
  d.addEventListener("loadedmetadata",e=>{if(e.target===player(b))updateTimeline(b);},true);
  d.addEventListener("error",()=>notify(b,"This format could not be displayed. Import a supported copy or try another revision.",true),true);
  d.addEventListener("keyup",()=>captureSelection(b));
  d.addEventListener("pointerup",()=>captureSelection(b));
  d.addEventListener("pointerdown",e=>{
    if(!b.regionMode||e.button!==0||b.busy)return;
    const hit=(e.target as HTMLElement).closest<HTMLElement>(".rb-hit");
    if(!hit)return;
    e.preventDefault();
    if(b.draft.body.trim()||b.draft.edit||b.draft.reply){notify(b,"Save the current note before placing another pin.",true);return;}
    const r=hit.getBoundingClientRect();
    if(!r.width||!r.height)return;
    const loc=(p:PointerEvent)=>[100*(p.clientX-r.left)/r.width,100*(p.clientY-r.top)/r.height].map(n=>Math.max(0,Math.min(100,Math.round(n*10)/10)));
    const [x,y]=loc(e);
    hit.setPointerCapture(e.pointerId);
    const move=(p:PointerEvent)=>{
      const [x2,y2]=loc(p);
      setRegion(b,[Math.min(x,x2),Math.min(y,y2),Math.abs(x2-x),Math.abs(y2-y)].map(n=>Math.round(n*10)/10));
    };
    const done=(p:PointerEvent)=>{
      move(p);
      if(b.draft.anchor.region!.slice(2).some(n=>n<0.5))setRegion(b,[Math.max(0,Math.min(98,x-1)),Math.max(0,Math.min(98,y-1)),2,2]);
      hit.removeEventListener("pointermove",move);
      hit.removeEventListener("pointerup",done);
      hit.removeEventListener("pointercancel",done);
      drawEditor(b,true);drawNotes(b);
      if(!canVoiceNote())notify(b,"This note stays private until you send it.");
    };
    hit.addEventListener("pointermove",move);
    hit.addEventListener("pointerup",done);
    hit.addEventListener("pointercancel",done);
  });
}
// Go directly to the scoped board. Do not mount an unrelated preview,
 // replace an active edit session or switch the selected working copy.
export function revealReviewCopy(a:Artifact):boolean {
  return !session && !!start(a);
}
function start(a?:Artifact) {
  const thread=activeThread();
  if(!thread||thread.archived||!inProject(thread.projectId)||(thread.worktree||"main")!==state.worktree){
    toast("Open an active chat and its working copy first.",true);return;
  }
  if(a&&(!inProject(a.projectId)||(a.threadId&&a.threadId!==thread.id))){toast("Open the original chat first.",true);return;}
  if(session)close(session);
  const dialog=document.createElement("dialog");
  dialog.id="review-board";dialog.setAttribute("aria-labelledby","rb-title");
  const b:Board={dialog,thread:thread.id,project:state.projectId??"",copy:state.worktree,asset:a,history:{versions:[],decisions:[]},page:1,compare:0,busy:false,generation:0,draft:fresh(),creating:!a,regionMode:false,checked:new Set()};
  session=b; b.draft=scratch.get(scope(b))??fresh();b.page=b.draft.anchor.page??1;
  document.body.appendChild(dialog);
  bind(b);
  dialog.innerHTML=heading(b)+`<div class="rb-form"><p>Opening this version…</p><button data-act="board-refresh">Retry</button></div>`+footer();
  suspendVoiceReview();dialog.showModal();
  if(a)void perform(b,()=>restore(b));else form(b,"new");
  return b;
}
async function saveNote(b:Board) {
  const d=b.draft, body=d.body.trim(),a=b.asset!;
  const prepare=find<HTMLInputElement>(b,".rb-float #rb-send-agent")?.checked;
  if(!body)throw new Error("Write the note you want to save.");
  if(!isCurrent(b))throw new Error("Switch back to the original working copy.");
  cancelVoiceNote();stopMic(true);
  if(paged(a.kind)&&!d.anchor.page)d.anchor.page=b.page;
  const region=d.anchor.region;
  if(region&&(region.some(n=>n<0)||!region[2]||!region[3]||region[0]+region[2]>100.001||region[1]+region[3]>100.001))
    throw new Error("Keep the selected area within the frame.");
  const saved=d.edit?(await updateComment(d.edit,{body})?{id:d.edit}:null):await createComment({
    targetKind:"artifact_note",artifactId:a.id,version:numberOf(a),requestId:d.id,body,
    replyTo:d.reply,quoteText:d.quote,anchor:d.anchor,
  });
  if(!own(b))return;
  if(!saved){notify(b,"Draft not saved. Refresh to check the version or retry. Your words are still here.",true);return;}
  b.checked.add(saved.id);b.draft=fresh();b.activeNote=undefined;if(paged(a.kind))b.draft.anchor.page=b.page;
  scratch.delete(scope(b));syncRegion(b,b.regionMode);drawEditor(b);drawNotes(b);
  notify(b,"Draft saved on this device. Choose the notes to send to this chat.");
  if(prepare){
    const comment=notes(b).find(c=>c.id===saved.id);
    if(comment)stageForAgent(b,comment);else notify(b,"Your note was saved. Refresh to verify the saved text before sharing.",true);
  }
}
function selectedNote(b:Board,button:HTMLElement) {
  const c=notes(b).find(x=>x.id===button.dataset.id);
  if(!c)throw new Error("This note changed. Refresh the review.");
  return c;
}
async function jump(b:Board,c:ReviewComment,mode:"reply"|"change"|"view") {
  if(b.draft.body.trim())throw new Error("Save your current note before opening another thread.");
  if(c.anchor?.page&&c.anchor.page!==b.page){
    const previous=b.page;
    b.page=c.anchor.page;
    try{await preview(b);}catch(error){b.page=previous;throw error;}
    if(!own(b))return;
    find<HTMLInputElement>(b,"#rb-page")!.value=String(b.page);
  }
  if(!own(b))return;
  b.activeNote=c.replyTo??c.id;
  b.draft={...fresh(),body:mode==="change"?c.body:"",anchor:{...c.anchor},quote:c.quoteText??undefined,
    reply:mode==="change"?c.replyTo??undefined:c.id,edit:mode==="change"?c.id:undefined};
  syncRegion(b,false);drawEditor(b,mode!=="view");
  revealRail(b);hideFloating(b);markers(b);drawNotes(b);
  const media=player(b);
  if(media&&c.anchor?.startMs!=null){media.pause();media.currentTime=c.anchor.startMs/1000;}
  const line=c.anchor?.paragraph;
  if(line){
    const target=find(b,`[data-rb-text] [data-rb-line="${line}"]`);
    if(target){target.scrollIntoView({block:"center"});target.animate([{background:"var(--vecto-wash)"},{background:"transparent"}],1800);}
  }
  const el=find(b,".rb-rect");
  if(el&&c.anchor?.region){const [x,y,w,h]=c.anchor.region;el.hidden=false;Object.assign(el.style,{left:x+"%",top:y+"%",width:w+"%",height:h+"%"});}
  notify(b,`Version ${c.version} · ${label(c.anchor??{},b.asset!.kind)}`);
}
async function decision(b:Board,choice:string) {
  const a=b.asset!, note=find<HTMLTextAreaElement>(b,"#rb-reason")?.value.trim()??"";
  if(choice==="changes_requested"&&!note)throw new Error("Add a change request before recording it.");
  if(focusGuard())throw new Error("Click again now that this window has focus.");
  const result=await post<{artifact:Artifact}>(`/api/artifacts/${encodeURIComponent(a.id)}/decision`,{decision:choice,note,expectedVersion:numberOf(a),expectedStatus:a.status??"pending",threadId:b.thread});
  if(!own(b))return;
  b.asset={...a,...result.artifact};
  await Promise.all([loadArtifacts(),refreshMessages()]);
  if(!own(b))return;
  await restore(b);
  notify(b,"Recorded in the original chat. No files or remote reviews changed.");
}
type BoardAction=(b:Board,button:HTMLElement)=>Promise<void>|void;
const action=(fn:BoardAction)=>(button:HTMLElement)=>{
  const b=session;
  if(!b||b.busy||!own(b)||!b.dialog.contains(button))return;
  if(b.asset&&!isCurrent(b)&&button.dataset.act!=="board-refresh"){notify(b,"Return to the original working copy.",true);return;}
  try{
    const result=fn(b,button);
    if(result)void perform(b,()=>result);
  }catch(e){notify(b,(e as Error).message,true);}
};
interface VoiceCreation {
  sessionId:string; projectId:string; threadId:string; worktree:string; requestId:string;
  prompt:string; model:string; provider:string;
}
function speakStatus(b:Board,message:string) {
  if(!own(b))return;
  const el=find(b,".rb-voice-status");
  if(el)el.textContent=message;
  if(!el||!el.getClientRects().length)notify(b,message);
}
function liveHeading(b:Board) {
  if(!canVoiceNote())return "";
  return `<div class="rb-voice"><span>${icon("wave",16)} Live voice</span>
    <span class="rb-voice-status" role="status">${b.paused?"Voice changes paused.":b.asset?.kind==="html"?"Checking the selected version…":"Use a voice note to comment on this item."}</span>
    <button data-act="board-voice-pause">Pause</button>
    ${b.asset?.kind==="html"?`<small class="rb-disclosure">Spoken changes send the instruction, selected area and mockup HTML to ${esc(state.model||"the selected model")}.</small>`:""}</div>`;
}
function armNote(b:Board,replace:boolean) {
  const element=find<HTMLTextAreaElement>(b,"#rb-body")!;
  if(!canVoiceNote()) {
    const draft=b.draft;
    toggleMic(find(b,"[data-act=board-mic]")!,element,undefined,()=>own(b)&&b.draft===draft&&element.isConnected,true);
    return;
  }
  const d=b.draft, key=targetKey(b);
  const buttons=find(b,".rb-note-buttons")!;
  const show=(value:boolean)=>{
    for (const btn of $$("[data-note-active]",buttons))btn.hidden=btn.dataset.noteActive!==String(value);
  };
  if(voiceNoteActive())return;
  show(true);
  captureVoiceNote({key,label:`${b.asset!.title} · v${numberOf(b.asset!)} · ${pinTarget(b)}`,field:element,replace,
    current:()=>own(b)&&d===b.draft&&targetKey(b)===key&&element.isConnected&&!b.busy,
    apply:text=>{element.value=text;d.body=text;saveDraft(b);element.focus();},
    onStatus:m=>speakStatus(b,m),onEnd:()=>show(false)});
  if(voiceNoteActive())b.paused=true;else show(false);
}
function targetKey(b:Board) {
  return JSON.stringify([scope(b),voice.status?.state.sessionId,b.asset?.status,b.page,b.compare,b.draft.id,b.draft.anchor,
    b.activeNote,b.draft.quote,b.draft.reply,b.draft.edit,state.model,activeThread()?.provider]);
}
function revisionTarget():ReviewVoiceTarget|null {
  const b=session,call=voice.status?.state.sessionId;
  if(!b||!b.asset||!call||!own(b)||b.paused||b.busy||b.creating||!find(b,'.rb-canvas [data-current="true"] iframe')||!isCurrent(b)||b.asset.kind!=="html"||b.asset.previewUrl||
    b.asset.status!=="pending"||b.draft.body.trim()||b.draft.edit||find(b,".rb-confirm:not([hidden])")||
    b.regionMode&&!b.draft.anchor.region)return null;
  const a=b.asset, version=numberOf(a),key=targetKey(b),model=state.model,provider=activeThread()?.provider;
  const selected=()=>own(b)&&!b.paused&&!b.creating&&!b.draft.body.trim()&&targetKey(b)===key&&
    b.asset?.id===a.id&&state.artifacts.some(x=>x.id===a.id&&numberOf(x)===version&&x.status==="pending");
  return {key,label:`${a.title} · v${version} · ${pinTarget(b)}`,current:selected,artifactId:a.id,version,
    threadId:b.thread,projectId:b.project,worktree:b.copy,onStatus:m=>speakStatus(b,m),
    onRevision:async (instruction:string,noteRequestId?:string)=>{
      if(!selected()||b.busy||!noteRequestId)return false;
      busy(b,true);
      try {
        const result=await post<{artifact:Artifact}>("/api/review/revise",{sessionId:call,requestId:token(),noteRequestId,projectId:b.project||"default",
          threadId:b.thread,worktree:b.copy,artifactId:a.id,expectedVersion:version,expectedStatus:a.status,
          anchor:b.draft.anchor,model,provider,instruction});
        const next=result.artifact;
        if(!selected()||next.id!==a.id||next.threadId!==b.thread||!inProject(next.projectId)||next.kind!=="html"||
            numberOf(next)!==version+1||next.status!=="pending")return false;
        saveDraft(b);b.asset=next;b.draft=fresh();b.activeNote=undefined;b.regionMode=false;b.checked.clear();
        b.compare=0;b.receipt=undefined;
        await loadArtifacts();if(!own(b))return false;
        await restore(b);
        notify(b,`Version ${numberOf(next)} is ready. Compare with v${version} or point to the next change. No approval recorded.`);
        return true;
      }catch(e){notify(b,(e as Error).message,true);return false;}
      finally{if(own(b))busy(b,false);}
    },
  };
}
export async function createVoiceReview(input:VoiceCreation,stillCurrent:()=>boolean):Promise<boolean>{
  if(!stillCurrent()||session||!input.prompt.trim())return false;
  const {sessionId,projectId,threadId,worktree,requestId,model,provider}=input;
  try{
    const {artifact}=await post<{artifact:Artifact}>("/api/review/revise",{sessionId,projectId,threadId,worktree,requestId,model,provider,instruction:input.prompt});
    if(!stillCurrent()||session||artifact.threadId!==threadId||!inProject(artifact.projectId)||artifact.status!=="pending"||
       artifact.kind!=="html"||numberOf(artifact)!==1)return false;
    await loadArtifacts();
    if(!stillCurrent()||session)return false;
    ox.selId=artifact.id;ox.tmp=null;ox.filter="all";
    start(artifact);return true;
  }catch(e){if(stillCurrent())toast((e as Error).message,true);return false;}
}

export function initBoard() {
  bindVoiceReview(revisionTarget);
  window.addEventListener("resize",()=>{if(session&&find(session,".rb-float"))positionFloating(session);});
  acts["board-dismiss-float"]=action(dismissFloating);
  on("nav",()=>{if(session&&!own(session))close(session);});
  on("worktree-reset",()=>{if(session)close(session);});
  acts["board-comments"]=action(b=>{
    const open=b.dialog.dataset.rbRail==="closed"||b.dialog.dataset.rbRail==="menu";
    railState(b,open?"open":"closed");
    hideFloating(b);
    if(open)drawNotes(b);
    find(b,"[data-act=board-comments]")?.focus();
  });
  acts["board-all-comments"]=action(b=>{
    const show=b.dialog.dataset.rbRail!=="menu";
    b.dialog.dataset.rbFilter="all";
    railState(b,show?"menu":"closed");
    hideFloating(b);
    drawNotes(b);
    if(show)find(b,"#rb-filter")?.focus({preventScroll:true});
  });
  acts["board-hide-comments"]=action(b=>{
    railState(b,"closed");
    find(b,"[data-act=board-comments]")?.focus();
  });
  acts["board-back-comments"]=action(b=>{
    b.activeNote=undefined;b.dialog.dataset.rbFilter="all";
    drawNotes(b);markers(b);
    find(b,"#rb-filter")?.focus({preventScroll:true});
  });
  acts["board-new"]=()=>{start();};
  acts["board-open"]=(button)=>{
    if(button.dataset.id!==ox.selId){toast("The selection changed. Open the current review copy.",true);return;}
    const a=state.artifacts.find(x=>x.id===button.dataset.id);if(a)start(a);
    else toast("The selected review copy is unavailable. Refresh the list.",true);
  };
  acts["board-snapshot"]=()=>{const b=start();if(b)void perform(b,()=>capture(b));};
  acts["board-close"]=()=>{if(session)close(session);};
  acts["board-cancel"]=action(b=>{
    b.capturing=undefined;
    if(!b.asset){close(b);return;}
    draw(b);return preview(b);
  });
  acts["board-import"]=action(importCopy);
  acts["board-capture"]=action(capture);
  acts["board-revise"]=action(b=>{saveDraft(b);form(b,agentMessages().length?"agent":"file");});
  acts["board-edit"]=action(b=>{if(!b.asset||!editable(b.asset))return;saveDraft(b);form(b,"edit");});
  acts["board-page"]=action((b,button)=>{
    const el=find<HTMLInputElement>(b,"#rb-page")!;
    el.value=String(Math.max(1,Math.min(count(b),b.page+Number(button.dataset.step))));
    el.dispatchEvent(new Event("change",{bubbles:true}));
  });
  acts["board-refresh"]=action(async b=>{
    const a=b.asset!;
    await loadArtifacts();if(!own(b))return;
    const updated=state.artifacts.find(x=>x.id===a.id);
    if(!updated)throw new Error("This copy is unavailable. The last loaded preview is still here.");
    const changed=numberOf(updated)!==numberOf(a);
    if(changed&&b.draft.body.trim())throw new Error("A newer version is available. Copy your note, then close and open the latest version to reattach it.");
    if(changed){b.checked.clear();b.draft=fresh();b.page=1;b.compare=numberOf(a);b.receipt=undefined;}
    b.asset=updated;await restore(b);
  });
  acts["board-region"]=action(b=>{
    if(!b.regionMode){
      if(b.draft.body.trim()||b.draft.edit)throw new Error("Save the current note before placing another pin.");
      const keepRange=timed(b.asset!.kind)&&!b.draft.reply&&b.draft.anchor.startMs!=null;
      b.activeNote=undefined;
      if(!keepRange){
        b.draft=fresh();
        if(timed(b.asset!.kind))markTime(b);
      }else player(b)?.pause();
    }
    syncRegion(b,!b.regionMode);drawEditor(b);drawNotes(b);
    if(b.regionMode){
      if(canVoiceNote())speakStatus(b,"Voice changes paused. Place a pin to select the target.");
      const hit=find(b,".rb-hit");
      hit?.setAttribute("tabindex","0");hit?.removeAttribute("aria-hidden");
      hit?.setAttribute("aria-label","Click to place a pin, or press Enter for the center. Arrow keys move it.");
      hit?.focus({preventScroll:true});
      notify(b,"Click on the item, drag over an area or press Enter to pin the center.");
    }
  });
  acts["board-time"]=action(b=>markTime(b));
  acts["board-end"]=action(b=>markTime(b,true));
  acts["board-quote"]=action(b=>quote(b));
  acts["board-mic"]=action(b=>armNote(b,false));
  acts["board-replace"]=action(b=>armNote(b,true));
  acts["board-cancel-note"]=action(()=>cancelVoiceNote());
  acts["board-finish-note"]=action(()=>{void finishVoiceNote();});
  acts["board-voice-pause"]=action(b=>{stopVoiceReview();cancelVoiceNote();b.paused=true;speakStatus(b,"Voice changes paused. Unmute the call explicitly to resume.");});
  acts["board-save"]=action(saveNote);
  acts["board-reset"]=action(b=>{
    b.activeNote=undefined;b.draft={...fresh(),body:b.draft.body};syncRegion(b,false);drawEditor(b,true);drawNotes(b);saveDraft(b);
  });
  acts["board-pin"]=action((b,button)=>{
    if(!button.dataset.id){drawEditor(b,true);return;}
    if(b.draft.body.trim())throw new Error("Save your note first, then open another pin.");
    const note=selectedNote(b,button);
    return jump(b,note,"view").then(()=>find(b,`[data-note="${CSS.escape(note.id)}"]`)?.scrollIntoView({block:"nearest"}));
  });
  acts["board-jump"]=action((b,button)=>jump(b,selectedNote(b,button),"view"));
  acts["board-change"]=action((b,button)=>jump(b,selectedNote(b,button),"change"));
  acts["board-reply"]=action((b,button)=>jump(b,selectedNote(b,button),"reply"));
  acts["board-delete"]=action(async(b,button)=>{
    const c=selectedNote(b,button);
    if(button.dataset.confirm!=="yes"){button.dataset.confirm="yes";button.textContent="Delete draft?";button.title="Confirm deletion of this draft";button.setAttribute("aria-label",button.title);return;}
    if(!await removeComment(c.id))throw new Error("Only unsent drafts without replies can be removed.");
    b.checked.delete(c.id);if(b.activeNote===c.id){b.activeNote=undefined;b.draft=fresh();drawEditor(b);}drawNotes(b);markers(b);
  });
  acts["board-resolve"]=action(async(b,button)=>{
    const c=selectedNote(b,button);
    if(!await updateComment(c.id,{status:c.status==="resolved"?"sent":"resolved"}))
      throw new Error("This note has changed. Refresh before trying again.");
    drawNotes(b);
  });
  acts["board-select"]=action(b=>{
    if(b.checked.size)b.checked.clear();else for(const c of notes(b))if(c.status==="draft")b.checked.add(c.id);
    drawNotes(b);
  });
  acts["board-send"]=action(async b=>{
    if(focusGuard())throw new Error("Click Send again now that this window has focus.");
    const ids=notes(b).filter(c=>c.status==="draft"&&b.checked.has(c.id)).map(c=>c.id);
    if(!ids.length||ids.some(id=>!drafts().some(c=>c.id===id)))throw new Error("A selected note changed. Refresh this review.");
    const ok=await sendBatch(ids);
    if(!own(b))return;
    if(!ok){drawNotes(b);throw new Error("Delivery was not confirmed. Check this chat and refresh before retrying.");}
    b.checked.clear();b.receipt=rv.receipt?.threadId===b.thread?rv.receipt.content:undefined;drawNotes(b);
    notify(b,`${ids.length} notes sent to ${activeThread()?.title}. No files or recordings were attached.`);
  });
  acts["board-draft"]=action(b=>{
    const ta=$<HTMLTextAreaElement>("#prompt");
    if(!ta||ta.value.trim()||state.chips.length)throw new Error("Your existing draft is safe. Open the original chat and finish it before preparing a new request.");
    if(!b.receipt)return;
    const body=b.receipt;
    close(b);
    ta.value=`Please prepare a revised version for review. Keep the original unchanged.\n\n${body}`;
    ta.dispatchEvent(new Event("input",{bubbles:true}));ta.focus();
  });
  acts["board-decide"]=action((b,button)=>{
    const confirm=find(b,".rb-confirm")!,choice=button.dataset.choice;
    confirm.hidden=false;cancelVoiceNote();syncVoiceReview();
    if(canVoiceNote())speakStatus(b,"Voice changes paused while you review this decision.");
    confirm.innerHTML=`<p>Record a decision on version ${numberOf(b.asset!)} in ${esc(activeThread()?.title)}. This does not apply or publish changes.</p>
    ${choice==="changes_requested"?`${spokenField("Change request", `<textarea id="rb-reason" rows="3" placeholder="What should change?"></textarea>`, { id: "rb-reason" })}`:""}
    <div class="rb-row"><button data-act="board-back">Cancel</button><button class="btn-cta" data-act="board-confirm" data-choice="${esc(choice)}">${choice==="approved"?"Approve":choice==="reopen"?"Reopen":"Record request"}</button></div>`;
    confirm.scrollIntoView({block:"nearest"});find(b,"#rb-reason, [data-act=board-back]")?.focus();
  });
  acts["board-back"]=action(b=>{find(b,".rb-confirm")!.hidden=true;syncVoiceReview();});
  acts["board-confirm"]=action((b,button)=>decision(b,button.dataset.choice!));
}
