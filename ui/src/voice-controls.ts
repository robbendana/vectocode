// Only expose workbench-owned navigation. Never export screen text, DOM
// selectors, draft values, page content, approval controls or secret fields.
import { state, emit, type View, type RpTab } from "./state";
import { loadProjects, loadThreads, openThread } from "./data";
import { showPanel } from "./panels";
import { visibleVoicePlan } from "./voice";

const pages = new Set(["review","security","chat","settings","extensions","schedules"]);
const panels = new Set(["browser","files","work","context","outputs","changes","voice"]);
const extSubtabs: Record<string, string> = {
  discover: "discover",
  mcp: "mcp",
  "mcp-servers": "mcp",
  servers: "mcp",
  skills: "skills",
  "skills-rules": "skills",
  rules: "skills",
  agents: "agents",
  plugins: "plugins",
  access: "access",
  "model-access": "access",
  models: "access",
};
const settingsSections: Record<string, string> = {
  general: "general",
  appearance: "appearance",
  theme: "appearance",
  themes: "appearance",
  voice: "voice",
  audio: "voice",
  speech: "voice",
  providers: "providers",
  plans: "providers",
  usage: "providers",
  "ai-plans": "providers",
  connectors: "connectors",
  connections: "connectors",
  tools: "connectors",
  apps: "connectors",
  extensions: "connectors",
  github: "github",
  shield: "shield",
  safety: "shield",
  worktrees: "shield",
  git: "shield",
  hooks: "shield",
  vault: "vault",
  passwords: "vault",
  secrets: "vault",
  workspace: "workspace",
  system: "workspace",
  browser: "workspace",
  context: "workspace",
  environment: "workspace",
  schedules: "workspace",
  companion: "workspace",
  parity: "workspace",
  project: "project",
};
const allowed = new Set([
  "open-palette","toggle-sb-nav","toggle-sb-convs","toggle-sb-quota","open-sb-filter","quota-win",
  "working-modes","modes-close","modes-compose","fleet-member","fleet-run","voice-refresh",
  "voice-plan-show","voice-plan-home","voice-plan-fleet","voice-plan-open","voice-plan-decision",
  "check-new","check-index","check-tab","check-section","check-options","check-guard","check-report",
  "check-reload","check-rule","check-pull","check-file","brw-new-tab","brw-select-tab","brw-back","brw-forward",
  "open-set-sec","sec-jump","settings-close","thread-first","thread-latest"
]);
const handles=new Map<string,{el:HTMLElement;owner:string;expires:number}>();
const owner=(session:string)=>JSON.stringify([session,state.view,state.projectId,state.threadId,state.worktree,state.rpTab]);
const key=(el:HTMLElement)=>el.dataset.act||el.id;

function blockingDialog(): "settings" | "modal" | null {
  const open = [...document.querySelectorAll('dialog[open], [aria-modal="true"]')].filter(
    (el) => el.getClientRects().length > 0,
  );
  const modal = open.find((el) => !el.matches("#settings-layer > #page"));
  if (!modal) return null;
  if (modal.closest("#settings-layer") || state.view === "settings" || state.view === "extensions") {
    return "settings";
  }
  return "modal";
}

function blockedReply(dialog: "settings" | "modal") {
  return {
    status: "blocked_by_dialog" as const,
    dialog,
    detail: "Ask the user to close the dialog or switch to chat first.",
  };
}

function normalizeSubtab(raw: unknown, table: Record<string, string>): string | null {
  if (typeof raw !== "string") return null;
  const k = raw.trim().toLowerCase().replace(/[\s_]+/g, "-");
  return k ? (table[k] ?? null) : null;
}

const eligible=(el:HTMLElement)=>allowed.has(key(el)) && el.isConnected && !!el.getClientRects().length &&
  !el.closest('[inert],[hidden],[aria-hidden=true],[disabled],[aria-disabled=true]') && getComputedStyle(el).visibility==="visible";

export async function voiceControl(tool:string, args:Record<string,string>,session:string,live:()=>boolean){
  const refused={status:"unavailable"};
  if(!live()||state.demo||!state.live)return refused;
  const dialog = blockingDialog();
  if(dialog)return blockedReply(dialog);
  if(tool==="workspace_view"){
    handles.clear();
    const view = String(args.view || "").trim().toLowerCase();
    let appliedSubtab: string | null = null;
    if(pages.has(view)){
      if(view==="extensions"){
        appliedSubtab = normalizeSubtab(args.subtab, extSubtabs);
        if(appliedSubtab) state.extTab = appliedSubtab;
      } else if(view==="settings"){
        appliedSubtab = normalizeSubtab(args.subtab, settingsSections);
        if(appliedSubtab) state.settingsSection = appliedSubtab;
      } else if(view==="chat"){
        state.rpExpanded = false;
      }
      state.view=view as View;
      document.body.classList.remove("m-sb","m-rp");
      emit("nav");
    } else if(panels.has(view)){
      if(view==="voice" && !visibleVoicePlan()){
        return {status:"no_active_voice_plan",detail:"No voice plan is pending right now."};
      }
      state.rpExpanded = false;
      showPanel(view as RpTab);
    } else return refused;
    return {
      status:"requested",
      view:state.view,
      panel:state.view==="chat"&&state.rpOpen?state.rpTab:null,
      ...(appliedSubtab ? {subtab:appliedSubtab} : {}),
    };
  }
  if(tool==="workspace_open_thread"){
    handles.clear();
    const start=owner(session);
    await Promise.all([loadProjects(),loadThreads()]);
    const postDialog = blockingDialog();
    if(postDialog)return blockedReply(postDialog);
    const task=state.threads.find(t=>!t.archived&&t.id===args.threadId);
    if(!task||!live()||start!==owner(session)||task.projectId&&task.projectId!=="default"&&!state.projects.some(p=>!p.archived&&p.id===task.projectId))return refused;
    if(task.id!==state.threadId)await openThread(task.id);
    else {state.view="chat";state.rpExpanded=false;emit("nav");}
    return {status:state.threadId===task.id&&state.view==="chat"?"opened":"unconfirmed"};
  }
  if(tool==="workspace_controls"){
    handles.clear();
    const query=String(args.query||"").toLowerCase();
    const controls=[];
    for(const el of document.querySelectorAll<HTMLElement>("button[data-act], #thread-first, #thread-latest")){
      if(!eligible(el))continue;
      const name=key(el);
      const namePart=(name==="open-set-sec"||name==="sec-jump")?el.dataset.sec:name==="quota-win"?el.dataset.win:
        ["check-tab","check-section"].includes(name)?el.dataset.key:"";
      const label=(name+" "+(namePart||"")).trim().replaceAll("-"," ");
      if(!label.toLowerCase().includes(query))continue;
      const handle=crypto.randomUUID();
      handles.set(handle,{el,owner:owner(session),expires:Date.now()+20000});
      controls.push({handle,label,position:controls.length+1});
      if(controls.length>=50)break;
    }
    return {status:"available",view:state.view,threadId:state.threadId,controls};
  }
  if(tool==="workspace_use"){
    const entry=handles.get(args.handle);
    handles.clear();
    if(!entry||entry.owner!==owner(session)||entry.expires<Date.now()||!eligible(entry.el))return refused;
    entry.el.click();
    return {status:"requested",view:state.view};
  }
  return refused;
}
