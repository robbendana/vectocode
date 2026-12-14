import { useAsTeamGoal } from "./fleet";
import { sentAttachments } from "./attachments";
import { acts } from "./actions";
import { patch } from "./api";
import { refreshMessages } from "./data";
import { $, $$, esc, icon } from "./dom";
import { readingMessage, readMessage } from "./duet";
import { getLang } from "./i18n";
import { isDictating, isTranscribing } from "./mic";
import { confirmBox } from "./overlays";
import { replyToMessage } from "./reply-editor";
import { activeThread, on, state, toast } from "./state";
import type { Message } from "./types";
import groups from "./message-emoji.json";
import "./message-actions.css";

const say = (en:string, es:string) => getLang() === "es" ? es : en;
const scope = () => JSON.stringify([state.projectId,state.threadId,state.worktree]);
const archived = () => activeThread()?.archived || state.demo;
const action = (name:string, glyph:string, title:string, extra="") =>
  `<button type="button" data-act="message-${name}" title="${esc(title)}" aria-label="${esc(title)}" ${extra}>${icon(glyph,16)}</button>`;
const reading = (id:string) => readingMessage() === id;
const readLabel = (id:string) => reading(id) ? say("Stop reading","Detener lectura") : say("Read aloud","Leer en voz alta");
const stamp = (m:Message) => {
  const date = new Date(m.createdAt ?? "");
  if (!Number.isFinite(+date)) return "";
  const locale = getLang() === "es" ? "es-MX" : "en-US";
  const format = { hour:"numeric", minute:"2-digit" } as const;
  return `<time datetime="${date.toISOString()}" title="${esc(date.toLocaleString(locale))}">${esc(date.toLocaleTimeString(locale,format))}</time>`;
};

export function deletedRow(m:Message) {
  const line = document.createElement("div");
  line.className = "message-deleted";
  line.dataset.message = m.id;
  line.innerHTML = `${say("Message deleted","Mensaje eliminado")} ${!archived() ? `<button data-act="message-restore">${say("Restore","Restaurar")}</button>` : ""}`;
  return line;
}

export function messageRow(m:Message, row:HTMLElement, replies:Message[]) {
  const el = document.createElement("div");
  const model = m.role === "assistant";
  el.className = model ? "message-row answer" : "message-row question";
  el.dataset.message = m.id;
  const pin = !!m.meta?.pinned;
  const reaction = m.meta?.reaction;
  const tools = document.createElement("div");
  tools.className = "message-tools";
  tools.translate = false;
  tools.innerHTML = `${action("copy","copy",say("Copy message","Copiar mensaje"))}
    ${action("reply","reply",say("Reply to message","Responder al mensaje"))}
    ${!archived() ? `<button type="button" data-act="fork-from-message" data-id="${esc(m.id)}" title="${esc(say("Fork from here","Bifurcar desde aquí"))}" aria-label="${esc(say("Fork from here","Bifurcar desde aquí"))}">${icon("branch",15)}</button>` : ""}
    ${!archived() ? action("pin","pin",pin ? say("Unpin message","Desfijar mensaje") : say("Pin message","Fijar mensaje"),`aria-pressed="${pin}"`) : ""}
    ${model ? action("read",reading(m.id) ? "stop" : "speaker",readLabel(m.id),`aria-pressed="${reading(m.id)}"`) : ""}
    ${!archived() ? action("react","react",say("Add reaction","Añadir reacción"),'aria-haspopup="dialog"') : ""}
    ${action("more","more",say("Message options","Opciones del mensaje"),'aria-haspopup="dialog"')}
    ${stamp(m)}`;
  el.append(row);
  sentAttachments(m,el);
  el.append(tools);
  if (reaction || replies.length) {
    const info = document.createElement("div");
    info.className = "message-tags";
    info.innerHTML = (reaction ? `<button data-act="message-remove" ${archived() ? "disabled" : ""} title="${say("Remove reaction","Quitar reacción")}">${esc(reaction)}</button>` : "") +
      (replies.length ? `<button data-act="message-replies">${replies.length} ${replies.length===1?say("reply","respuesta"):say("replies","respuestas")}</button>` : "");
    el.append(info);
  }
  return el;
}

const choices = groups.map(([, , entries]) => entries.split("|").map(entry => {
  const [glyph,...words] = entry.split(" ");
  return {glyph, keywords: words.join(" ")};
}));
const all = choices.flat();
let recent:string[] = [];
try {
  const saved = JSON.parse(localStorage.getItem("vc.recentEmoji") || "[]");
  if (Array.isArray(saved)) recent = saved.filter(g => all.some(e => e.glyph === g)).slice(0,8);
} catch { /* private browsing */ }
const normalize = (s:string) => s.normalize("NFD").replace(/\p{M}/gu,"").toLowerCase().trim();
function results(query:string) {
  const term = normalize(query);
  const sections = [recent.map(g => all.find(e => e.glyph === g)!), ...choices];
  return sections.map((section,i) => {
    if (!i && term) return "";
    const title = i ? groups[i-1][getLang()==="es"?1:0] : say("Recent","Recientes");
    const items = section.filter(e => normalize(e.glyph+" "+e.keywords).includes(term));
    return !items.length ? "" : `<h4 id="emoji-${i}">${esc(title)}</h4><div class="emoji-grid">${items.map(e =>
      `<button data-act="message-emoji" data-glyph="${e.glyph}" title="${esc(e.keywords)}" aria-label="${esc(e.keywords)}">${e.glyph}</button>`).join("")}</div>`;
  }).join("") || `<p role="status">${say("No emoji found","No se encontraron emojis")}</p>`;
}

let popup: HTMLDialogElement | undefined;
let origin: HTMLElement | undefined;
const close = () => { popup?.close(); popup?.remove(); popup = undefined; origin = undefined; };
function show(button:HTMLElement, html:string, label:string) {
  close();
  origin = button;
  const box = popup = document.createElement("dialog");
  box.className = "message-popup";
  box.translate = false;
  box.setAttribute("aria-label",label);
  box.innerHTML = html;
  document.body.append(box);
  const rect = button.getBoundingClientRect();
  box.showModal();
  box.style.left = Math.max(8,Math.min(innerWidth-box.offsetWidth-8,rect.left-12))+"px";
  box.style.top = Math.max(8,rect.bottom+box.offsetHeight+12<innerHeight ? rect.bottom+5 : rect.top-box.offsetHeight-5)+"px";
  box.addEventListener("cancel", close);
  box.addEventListener("click", e => { const r=box.getBoundingClientRect(); if (e.target===box && (e.clientX<r.left || e.clientX>r.right || e.clientY<r.top || e.clientY>r.bottom)) close(); });
  box.addEventListener("keydown", e => {
    // A search field can consume Escape to clear its value before the
    // native dialog sees a cancel request. One press should close the picker.
    if (e.key==="Escape" && !e.isComposing) {
      e.preventDefault();
      e.stopPropagation();
      close();
      if (button.isConnected) button.focus({preventScroll:true});
      return;
    }
    const keys = ["ArrowUp","ArrowDown","ArrowLeft","ArrowRight"];
    if (!keys.includes(e.key)) return;
    const buttons = $$("button[data-glyph], button[data-jump], button[data-act=message-link], button[data-act=message-goal], button[data-act=message-delete]",box);
    const index = buttons.indexOf(document.activeElement as HTMLElement);
    if (index < 0 && e.key !== "ArrowDown") return;
    e.preventDefault();
    const step = buttons[0]?.dataset.glyph ? 8 : 1;
    const next = index < 0 ? 0 : index + [-step,step,-1,1][keys.indexOf(e.key)];
    if (next<0) $("input",box)?.focus(); else buttons[next]?.focus();
  });
  return box;
}

function source(b:HTMLElement) {
  const row = (origin ?? b).closest<HTMLElement>("[data-message]");
  return state.messages.find(m => row?.isConnected && m.id === row.dataset.message && (!m.threadId || m.threadId===state.threadId));
}
async function save(b:HTMLElement, op:string, glyph="") {
  const m = source(b), thread = state.threadId, before = scope();
  close();
  if (!m || !thread || archived()) return;
  if (op === "delete" && !await confirmBox(say("Delete message?","¿Eliminar mensaje?"),
    say("The message will be replaced with Restore in this chat. Saved quotes, prior summaries and work already started will stay.",
        "Podrás restaurar el mensaje en este chat. Se conservarán las citas, los resúmenes anteriores y el trabajo iniciado."), say("Delete","Eliminar"))) return;
  if (before !== scope() || !state.messages.some(x => x.id===m.id && x.content===m.content)) return;
  try {
    await patch(`/api/threads/${thread}/messages/${m.id}`, {projectId:state.projectId || "default",worktree:state.worktree,
      action:op,expectedContent:m.content,expectedPinned:!!m.meta?.pinned,expectedReaction:m.meta?.reaction || "",reaction:glyph});
    if (glyph) {
      recent = [glyph,...recent.filter(g => g!==glyph)].slice(0,8);
      try { localStorage.setItem("vc.recentEmoji",JSON.stringify(recent)); } catch { /* memory only */ }
    }
    if (before !== scope()) return;
    await refreshMessages();
    if (before===scope()) $(`[data-message="${CSS.escape(m.id)}"] :is([data-reply-source],[data-act=message-restore])`)?.focus({preventScroll:true});
  } catch(e) { if (before===scope()) toast((e as Error).message,true); }
}

export function initMessageActions() {
  acts["message-copy"] = async b => {
    const m = source(b);
    if (!m) return;
    try { await navigator.clipboard.writeText(m.content); toast(say("Message copied","Mensaje copiado")); }
    catch { toast(say("Select the text and use Copy.","Selecciona el texto y usa Copiar."),true); }
  };
  acts["message-reply"] = b => {
    const host = b.closest(".message-row")?.querySelector<HTMLElement>("[data-reply-source]");
    if (host) replyToMessage(host);
  };
  acts["message-read"] = b => {
    const m = source(b);
    if (!m) return;
    if (isDictating() || isTranscribing()) { toast(say("Finish dictating first.","Termina el dictado primero.")); return; }
    readMessage(m,m.content);
  };
  on("reading", () => {
    for (const b of $$('[data-act="message-read"]')) {
      const id = b.closest<HTMLElement>("[data-message]")!.dataset.message!;
      b.title = readLabel(id);
      b.setAttribute("aria-label",b.title);
      b.setAttribute("aria-pressed",String(reading(id)));
      b.innerHTML = icon(reading(id) ? "stop" : "speaker",16);
    }
  });
  acts["message-pin"] = b => save(b,source(b)?.meta?.pinned?"unpin":"pin");
  acts["message-restore"] = b => save(b,"restore");
  acts["message-delete"] = b => save(b,"delete");
  acts["message-remove"] = b => save(b,"react");
  acts["message-emoji"] = b => save(b,"react",source(b)?.meta?.reaction===b.dataset.glyph?"":b.dataset.glyph);
  acts["message-react"] = b => {
    const title = say("Search emoji","Buscar emoji");
    const box = show(b,`<div class="emoji-body"><input type="search" class="field" id="emoji-search" autofocus placeholder="${title}" aria-label="${title}">
      <div class="emoji-results">${results("")}</div><div class="emoji-categories">${groups.map(([en,es],i) =>
      `<button data-act="message-category" data-index="${i+1}" aria-label="${say(en,es)}" title="${say(en,es)}">${choices[i][0].glyph}</button>`).join("")}</div></div>`,title);
    $("input",box)!.addEventListener("input",e => {
      const area = $(".emoji-results",box)!;
      area.innerHTML = results((e.target as HTMLInputElement).value);
      area.scrollTop = 0;
    });
  };
  acts["message-category"] = b => {
    const field = $<HTMLInputElement>("#emoji-search")!;
    field.value = "";
    field.dispatchEvent(new Event("input"));
    $(`#emoji-${b.dataset.index}`)?.scrollIntoView({block:"start"});
  };
  const list = (items:Message[]) => items.map(m => `<button data-act="message-jump" data-jump="${esc(m.id)}" class="ell">${esc(m.content.slice(0,100))}</button>`).join("");
  acts["message-link"] = async b => {
    const m=source(b);
    close();
    if (!m) return;
    try {
      await navigator.clipboard.writeText("vectocode://message/"+encodeURIComponent(m.id));
      toast(say("Message link copied","Enlace del mensaje copiado"));
    } catch { toast(say("Clipboard unavailable","Portapapeles no disponible"),true); }
  };
  acts["message-goal"] = async b => {
    const m = source(b);
    close();
    if (m) await useAsTeamGoal(m);
  };
  acts["message-more"] = b => {
    const m = source(b);
    const canUse = !archived() && !state.busy && m?.content.trim() && m.content.length <= 16000 && !m.meta?.deleted;
    const pins = state.messages.filter(m => m.meta?.pinned && (!m.threadId || m.threadId===state.threadId));
    const title = say("Pinned in this chat","Fijados en este chat");
    show(b,`<div class="message-list"><button data-act="message-link">${say("Copy message link","Copiar enlace del mensaje")}</button>
      ${canUse ? `<button data-act="message-goal">${say("Use as team goal","Usar como objetivo del equipo")}</button>` : ""}${pins.length ? `<h4>${title}</h4>${list(pins)}` : ""}
      ${archived() ? `<p>${say("Read only","Solo lectura")}</p>` : `<button data-act="message-delete">${icon("trash",16)}${say("Delete message","Eliminar mensaje")}</button>`}</div>`,b.title);
  };
  acts["message-replies"] = b => {
    const m = source(b);
    if (m) show(b,`<div class="message-list">${list(state.messages.filter(x=>x.meta?.replyTo?.messageId===m.id))}</div>`,b.innerText);
  };
  acts["message-jump"] = b => {
    close();
    const el = $(`[data-reply-source="${CSS.escape(b.dataset.jump!)}"]`);
    el?.scrollIntoView({block:"center"}); el?.focus({preventScroll:true});
  };
  on("nav",close);
  on("thread",() => { if (origin && !origin.isConnected) close(); });
  window.addEventListener("resize", close);
}
