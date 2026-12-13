import { loadThreads, openThread, refreshMessages, registerRun } from "./data";
import { acts } from "./actions";
import { get,post,patch,q } from "./api";
import { $, $$, esc, lsSet } from "./dom";
import { state, emit, on, toast } from "./state";
import { loadDiff, showPanel } from "./panels";
import { body, list, frame, current, projects, preferences } from "./check-views";
import type { CheckState, Detail, Guard, Inbox, Kind, Report, Rule } from "./check-views";
import type { Worktree, LocalEndpoint } from "./types";
import "./project-checks.css";

type History={reports:Report[];advice?:string};
let view:CheckState|undefined;
const shown=(s:CheckState)=>s===view&&state.view===s.kind&&!!$("#project-checks");
const initial=(kind:Kind)=>kind==="security"?"Scans":"Pull requests";

function rows(s:CheckState){
  const el=$("#ck-list");
  if(el&&shown(s))el.innerHTML=list(s);
}
function show(s:CheckState,focus=false){
  const el=$("#ck-body");
  if(!el||!shown(s))return;
  rows(s);
  el.innerHTML=`${body(s)}<div role="status">${s.busy?"":esc(s.message)}</div>`;
  const root=$("#project-checks")!;
  root.classList.toggle("ck-show",!!s.standalone);
  if(focus){
    el.parentElement!.scrollTop=0;
    el.tabIndex=-1;el.focus({preventScroll:true});
  }
}
function draw(s:CheckState){
  if(!shown(s))return;
  $("#project-checks")!.innerHTML=frame(s);
  show(s);
}
function select(s:CheckState,pane:string,n=-1,f=-1){
  s.pending=undefined;s.pane=pane;s.selected=n;s.finding=f;s.standalone=true;s.message="";
  if(pane!=="pull"&&pane!=="new")s.pull=undefined;
  show(s,true);
}

function open(kind:Kind,pid:string,wt:string,tab=initial(kind)){
  const s:CheckState={kind,pid,wt,tab,query:"",filter:"All findings",pane:tab==="Rules"?"rules":"new",selected:-1,finding:-1,
    reports:[],repositories:[],copies:pid===state.projectId?state.worktrees:[],models:[],area:kind==="security"?"tree":"changes",
    section:"Overview",message:"",loading:true,busy:false,historyError:false,inboxError:false};
  view=s;
  draw(s);
  if(!current(s)||state.demo)return;
  void get<History>(`/api/projects/${encodeURIComponent(s.pid)}/checks${q({kind,worktree:wt})}`).then(data=>{
    if(!s.busy&&s.loading)s.reports=data.reports||[];
  }).catch(()=>{s.historyError=true;}).finally(()=>{s.loading=false;rows(s);});
  if(pid!==state.projectId)void get<{worktrees:Worktree[]}>(`/api/projects/${encodeURIComponent(s.pid)}/worktrees`).then(data=>{
    s.copies=data.worktrees||[];
    if(shown(s)&&s.pane==="new"){
      const control=$<HTMLSelectElement>('[name="copy"]',$("#ck-form")!);
      for(const w of s.copies)if(control&&!w.isMain&&w.name!==wt)control.add(new Option(w.branch||w.name,w.name));
    }
  }).catch(()=>{});
  if(kind==="security"){
    void get<Guard>("/api/project-checks/guard").then(g=>{s.guard=g;rows(s);if(s.pane==="guard")show(s);}).catch(()=>{});
    void get<{repositories:CheckState["repositories"]}>("/api/project-checks/repositories").then(r=>{s.repositories=r.repositories||[];rows(s);}).catch(()=>{});
  }else{
    void get<Inbox>(`/api/projects/${encodeURIComponent(s.pid)}/github/reviews${q({worktree:wt})}`).then(data=>{
      if(!Array.isArray(data.pulls))throw Error();
      s.inbox=data;
    }).catch(()=>{s.inboxError=true;}).finally(()=>rows(s));
    void get<{rules:Rule[]}>(`/api/projects/${encodeURIComponent(s.pid)}/rules${q({worktree:wt})}`).then(r=>{s.rules=r.rules;rows(s);}).catch(()=>{});
  }
}

export function renderProjectChecks(kind:Kind){
  const pid=state.projectId||projects()[0]?.id||"";
  if(view?.kind===kind&&view.busy){draw(view);return;}
  open(kind,pid,pid===state.projectId?state.worktree:"main");
}

export async function checkCurrentProject(kind:Kind):Promise<boolean>{
  if(!state.projectId || state.demo || view?.busy){
    toast("Choose an available project and let running checks finish first.",true);
    return false;
  }
  const {projectId,worktree,threadId}=state;
  state.view=kind;
  document.body.classList.remove("m-sb","m-rp");
  emit("outputs-exit-big","nav");
  const target=view;
  if(!target||!shown(target)||target.pid!==projectId||target.wt!==worktree||target.kind!==kind||threadId!==state.threadId){
    toast("Check the selected project before starting.",true);
    return false;
  }
  await run(target);
  return target.pane==="report";
}

async function run(s:CheckState,form?:HTMLFormElement){
  if(!shown(s)||!current(s)||s.busy||state.demo)return;
  const data=form?new FormData(form):null;
  const request:Record<string,unknown>={kind:s.kind,worktree:s.wt};
  const origin=state.threads.find(t=>t.id===state.threadId&&!t.archived&&t.projectId===s.pid&&(t.worktree||"main")===s.wt);
  if(origin)request.threadId=origin.id;
  if(data){
    request.area=s.area==="folder"?"tree":s.area;
    if(s.area==="folder"||s.area==="commit"){
      const path=String(data.get("scope")||"").trim();
      if(!path){toast("Choose a folder or commit.",true);return;}
      request[s.area]=path;
    }
    if(s.area==="pull"){
      if(!s.pull||!s.inbox?.repo){toast("Choose a pull request first.",true);return;}
      const {number,head,baseSha}=s.pull.pull;
      Object.assign(request,{number,head,base:baseSha,repo:s.inbox.repo});
    }
    if(data.get("depth")==="deep")request.deep=true;
    if(data.get("reviewer")){
      request.reviewer=JSON.parse(String(data.get("reviewer")));
      request.effort=data.get("effort");
      request.context=data.get("context");
    }
  }
  s.busy=true;s.loading=false;s.standalone=true;
  s.message=request.reviewer?"Preparing evidence for the chosen model.":"Local checks only. No model tokens used.";
  show(s,true);
  try{
    const result=await post<History>(`/api/projects/${encodeURIComponent(s.pid)}/checks`,request);
    if(!result?.reports?.length)throw Error();
    s.reports=result.reports;s.advice=result.advice;s.adviceId=s.reports[0].id;
    s.pane="report";s.selected=0;s.finding=-1;s.tab=s.kind==="security"?"Scans":"History";s.query="";s.message="";
    s.repositories=s.repositories.filter(r=>r.project!==s.pid||r.worktree!==s.wt);
    const r=s.reports[0];
    s.repositories.unshift({project:s.pid,worktree:s.wt,at:r.at,open:r.findings.length,total:r.total});
  }catch{
    s.message="Couldn’t finish this check. Verify the folder, working copy or revision and try again.";
  }finally{s.busy=false;draw(s);}
}

async function request(s:CheckState,n:number){
  const repo=s.inbox?.repo;
  if(!repo||!Number.isSafeInteger(n)||n<1)return;
  s.pull=undefined;s.section="Overview";select(s,"pull");s.pending=n;
  try{
    const head=s.inbox?.pulls.find(p=>p.number===n)?.head;
    const d=await get<Detail>(`/api/projects/${encodeURIComponent(s.pid)}/github/reviews${q({worktree:s.wt,repo,number:n,head})}`);
    if(!shown(s)||s.pending!==n)return;
    if(d.pull?.number!==n||(head&&d.pull.head!==head))throw Error();
    s.pull=d;
  }catch{
    if(s.pending!==n)return;
    s.pane="new";s.message="This request changed or is unavailable. Refresh and try again.";
  }
  show(s,true);
}

async function jump(s:CheckState,i:number){
  const f=s.reports[s.selected]?.findings[i];
  if(!f||s.pid!==state.projectId||s.wt!==state.worktree)return;
  showPanel("changes");await loadDiff();
  if(state.projectId!==s.pid||state.worktree!==s.wt||state.rpTab!=="changes"||state.view!=="chat")return;
  const file=$$<HTMLDetailsElement>(".diff-file").find(el=>el.dataset.file===f.path);
  const hit=file&&$$(".dl.add",file).find(el=>el.dataset.gutter===String(f.line)&&el.closest<HTMLElement>(".hunk")?.dataset.staged===String(f.staged));
  if(!file||!hit){toast("This line is no longer in the current changes.",true);return;}
  file.open=true;hit.tabIndex=-1;hit.focus({preventScroll:true});hit.scrollIntoView({block:"center",inline:"nearest"});
}

async function change(s:CheckState,input:HTMLSelectElement){
 if(s.busy)return;
 const value=input.value;
 switch(input.name){
  case "filter":s.filter=value;rows(s);break;
  case "project":open(s.kind,value,"main");break;
  case "copy":open(s.kind,s.pid,value);break;
  case "area":s.area=value;show(s);$("#ck-form [name=area]")?.focus();break;
  case "reviewer":$("#ck-model")!.hidden=!value;break;
  case "decision":{
   const r=s.reports[s.selected],i=Number(input.dataset.n);
   const f=r?.findings[i];if(!f||!r.id)return;
   input.disabled=true;
   try{
    await patch(`/api/projects/${encodeURIComponent(s.pid)}/checks`,{kind:s.kind,worktree:s.wt,report:r.id,index:i,status:value});
    f.status=value;
    const repo=s.repositories.find(a=>a.project===s.pid&&a.worktree===s.wt&&a.at===r.at);
    if(repo)repo.open=r.findings.filter(item=>!item.status||item.status==="open").length;
    if(s.reports[s.selected]===r){show(s);$(`[name=decision][data-n="${i}"]`)?.focus();}
   }catch{toast("Couldn’t save the decision.",true);input.value=f.status||"open";input.disabled=false;}
   break;
  }
 }
}
export function initProjectChecks(){
  acts["project-checks"]=b=>{
    state.view=b.dataset.check==="security"?"security":"review";
    document.body.classList.remove("m-sb","m-rp");emit("nav");
  };
  const act=(fn:(s:CheckState,b:HTMLElement)=>void)=>(b:HTMLElement)=>{if(view&&shown(view)&&!view.busy)fn(view,b);};
  acts["check-models"]=act(async(s,b)=>{
    b.setAttribute("disabled","");
    try {
      const data=await post<{endpoints:LocalEndpoint[]}>("/api/providers/detect-local");
      if(!shown(s)||!b.isConnected)return;
      const menu=$<HTMLSelectElement>("#ck-form [name=reviewer]")!;
      const found=Array.from(new Set(data.endpoints.filter(e=>e.reachable).flatMap(e=>e.models)));
      for(const model of found)if(!s.models.includes(model)){
        menu.add(new Option(model+" · Local",JSON.stringify({provider:"local",model})));s.models.push(model);
      }
      if(found.length){b.textContent="Local models available";menu.focus();}
      else toast("No local models found.");
    }catch{toast("Couldn’t check local models.",true);}
    finally{b.removeAttribute("disabled");}
  });
  acts["check-fix"]=act(async(s,b)=>{
    const r=s.reports[s.selected],threadId=r?.origin?.threadId,index=Number(b.dataset.n);
    if(!r?.id||!threadId||r.fixRequested||!r.seal||state.demo)return;
    s.busy=true;b.setAttribute("disabled","");
    try{
      const result=await post(`/api/projects/${encodeURIComponent(s.pid)}/checks/fix`,{report:r.id,kind:s.kind,worktree:s.wt,threadId,...(index>=0?{index}:{})});
      if(!result?.run?.id||result.run.threadId!==threadId)throw Error("Check the original chat before trying again.");
      r.fixRequested=true;
      await loadThreads();
      if(!shown(s))return;
      if(state.threadId!==threadId)await openThread(threadId);
      else{state.view="chat";emit("nav");}
      if(state.threadId===threadId){registerRun(result.run);await refreshMessages();}
    }catch(error){toast((error as Error).message,true);}
    finally{s.busy=false;b.removeAttribute("disabled");}
  });
  acts["check-new"]=act(s=>{s.area=s.kind==="security"?"tree":"changes";s.pull=undefined;select(s,"new");});
  acts["check-index"]=act(s=>{s.standalone=false;$("#project-checks")?.classList.remove("ck-show");$("#review-filter")?.focus();});
  acts["check-tab"]=act((s,b)=>{
    s.tab=b.dataset.key!;s.query="";s.standalone=false;s.filter="All findings";s.pending=undefined;
    if(s.pane==="pull"||s.pane==="preferences"||s.pane==="rules"){
      s.pane="new";s.area=s.kind==="security"?"tree":"changes";s.pull=undefined;
    }
    if(s.tab==="Rules"){s.pane="rules";s.selected=-1;}
    draw(s);$('.ck-index [aria-pressed="true"]')?.focus();
  });
  acts["check-reload"]=act(s=>open(s.kind,s.pid,s.wt,s.tab));
  acts["check-project"]=act((s,b)=>open(s.kind,b.dataset.pid!,b.dataset.wt!));
  acts["check-options"]=act(s=>select(s,"preferences"));
  acts["check-pref"]=act((s,b)=>{
    const key=b.dataset.key!,prefs=preferences();
    if(key==="Compact"||key==="Detailed")prefs.compact=key==="Compact";
    else prefs.shown=prefs.shown.includes(key)?prefs.shown.filter(v=>v!==key):[...prefs.shown,key];
    if(!prefs.shown.length)return;
    lsSet("vc.review.groups",prefs);show(s);$$("[data-act=check-pref]").find(el=>el.dataset.key===key)?.focus();
  });
  acts["check-report"]=act((s,b)=>select(s,"report",Number(b.dataset.n),Number(b.dataset.f??-1)));
  acts["check-rule"]=act((s,b)=>select(s,"rules",Number(b.dataset.n)));
  acts["check-guard"]=act(s=>select(s,"guard"));
  acts["check-toggle"]=act(async(s,b)=>{
    if(!s.guard?.desktop)return;
    b.setAttribute("disabled","");
    try{s.guard=await post<Guard>("/api/project-checks/guard",{enabled:!s.guard.enabled});}
    catch{toast("The policy was not changed.",true);}
    if(s.pane==="guard")show(s);
  });
  acts["check-pull"]=act((s,b)=>void request(s,Number(b.dataset.n)));
  acts["check-section"]=act((s,b)=>{s.section=b.dataset.key!;show(s);$('.ck-detail [aria-pressed="true"]')?.focus();});
  acts["check-this-pull"]=act(s=>{s.area="pull";select(s,"new");});
  acts["scan-changes"]=act(s=>void run(s));
  acts["check-file"]=act((s,b)=>void jump(s,Number(b.dataset.n)));
  document.addEventListener("submit",e=>{
    const form=e.target as HTMLFormElement;
    if(form.id==="ck-form"&&view){e.preventDefault();void run(view,form);}
  });
  document.addEventListener("input",e=>{
    const input=e.target as HTMLInputElement;
    if(input.id==="review-filter"&&view){view.query=input.value;rows(view);}
  });
  document.addEventListener("change",e=>{
    const el=e.target;
    if(view&&el instanceof HTMLSelectElement&&el.closest("#project-checks"))void change(view,el);
  });
  for(const event of ["project-reset","worktree-reset"])on(event,()=>{view=undefined;});
}
