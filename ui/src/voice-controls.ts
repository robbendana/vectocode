// Only expose workbench-owned navigation. Never export screen text, DOM
// selectors, draft values, page content, approval controls or secret fields.
import { state, emit, type View, type RpTab } from "./state";
import { loadProjects, loadThreads, openThread } from "./data";
import { showPanel } from "./panels";

const pages = new Set(["review","security","chat","settings","extensions","schedules"]);
const panels = new Set(["browser","files","work","context","outputs","changes"]);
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
const blocked=()=>[...document.querySelectorAll('dialog[open], [aria-modal=true]')].some(el=>
  !el.matches('#settings-layer > #page') && el.getClientRects().length>0);
const eligible=(el:HTMLElement)=>allowed.has(key(el)) && el.isConnected && !!el.getClientRects().length &&
  !el.closest('[inert],[hidden],[aria-hidden=true],[disabled],[aria-disabled=true]') && getComputedStyle(el).visibility==="visible";

export async function voiceControl(tool:string, args:Record<string,string>,session:string,live:()=>boolean){
  const refused={status:"unavailable"};
  if(!live()||state.demo||!state.live||blocked())return refused;
  if(tool==="workspace_view"){
    handles.clear();
    if(pages.has(args.view)){
      state.view=args.view as View;
      document.body.classList.remove("m-sb","m-rp");
      emit("nav");
    } else if(panels.has(args.view)) showPanel(args.view as RpTab);
    else return refused;
    return {status:"requested",view:state.view,panel:state.view==="chat"&&state.rpOpen?state.rpTab:null};
  }
  if(tool==="workspace_open_thread"){
    handles.clear();
    const start=owner(session);
    await Promise.all([loadProjects(),loadThreads()]);
    const task=state.threads.find(t=>!t.archived&&t.id===args.threadId);
    if(!task||!live()||blocked()||start!==owner(session)||task.projectId&&task.projectId!=="default"&&!state.projects.some(p=>!p.archived&&p.id===task.projectId))return refused;
    if(task.id!==state.threadId)await openThread(task.id);
    else {state.view="chat";emit("nav");}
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
