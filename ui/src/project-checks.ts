import { acts } from "./actions";
import { get, post, q } from "./api";
import { $, $$, esc, icon } from "./dom";
import { activeProject, missingWorktree, on, state } from "./state";
import { loadDiff, showPanel } from "./panels";
import { reviewInbox } from "./github";
import "./project-checks.css";

type Kind="security"|"review";
type Finding={path:string;line:number;level:string;title:string;fix:string;staged:boolean};
type Report={at:number;checked:number;lines:number;total:number;skipped:number;findings:Finding[]};
type History={reports:Report[]};
let mode:Kind|undefined;
let request=0;
let snapshot:{key:string;reports:Report[];busy:boolean;error?:string}|undefined;
const scope=()=>JSON.stringify([state.projectId,state.worktree,mode]);
const active=()=>state.rpTab==="changes" && mode;
const valid=()=>!!state.projectId && !missingWorktree() && !state.demo;
function refresh(){
  const host=$("#project-checks");
  if(host && active()) host.innerHTML=checksHtml();
}
async function load(scan:boolean) {
  const pid=state.projectId,worktree=state.worktree,kind=mode;
  if(!pid || !kind || !valid()) return;
  const key=scope();
  const id=++request;
  const current=snapshot={key,reports:snapshot?.key===key?snapshot.reports:[],busy:true} as NonNullable<typeof snapshot>;
  refresh();
  try {
    const response=scan ?
      await post<History>(`/api/projects/${encodeURIComponent(pid)}/checks`,{kind,worktree}) :
      await get<History>(`/api/projects/${encodeURIComponent(pid)}/checks${q({worktree,kind})}`);
    if(!Array.isArray(response.reports)) throw new Error();
    current.reports=response.reports;
    if (scan && id===request && key===scope() && active()) await loadDiff();
  } catch {current.error="Check unavailable. Verify the active working copy and retry.";}
  current.busy=false;
  if(id===request && key===scope()) refresh();
}
function reportHtml(r:Report,index:number) {
  return `<details ${index===0?"open":""} class="check-report">
    <summary>${esc(new Date(r.at).toLocaleString())} · ${r.total} to review</summary>
    <p>${r.checked} files · ${r.lines} added lines · ${r.skipped} skipped</p>
    ${r.findings.map(f=>`<div class="check-result"><strong>${esc(f.level)} · ${esc(f.title)}</strong>
      <button data-act="check-file" data-staged="${f.staged}" data-gutter="${f.line}" data-path="${esc(f.path)}">${esc(f.path)} · line ${f.line}${f.staged?" · staged":""}</button>
      <p>${esc(f.fix)}</p></div>`).join("")}
    ${!r.lines?"No added text to check.":!r.total?"No patterns matched in these lines.":r.total>r.findings.length?"Showing the first 100 findings.":""}
  </details>`;
}
function checksHtml(){
  const security=mode==="security", data=snapshot?.key===scope()?snapshot:null;
  return `<div class="check-switch">${(["review","security"] as const).map(kind=>`<button data-act="project-checks" data-check="${kind}" aria-pressed="${kind===mode}">${icon(kind==="review"?"branch":"shield",15)}${kind==="review"?"Code Review":"Security"}</button>`).join("")}</div>
    <h3>${esc(activeProject()?.name || "Choose a project")} · ${esc(state.worktree)}</h3>
    <p>${security?"Check for private key markers, disabled certificate verification, network bindings and broad workflow permissions.":"Check for merge markers, filtered tests, forgotten debugging and unfinished paths. Select a line in the diff to leave feedback."}</p>
    <p>Local checks cover added lines in tracked text changes only. Findings need human review. Rerun after edits.</p>
    <button class="btn-sec btn-sm" data-act="scan-changes" ${!valid() || data?.busy?"disabled":""}>${data?.busy?"Checking…":security?"Scan changes":"Check changes"}</button>
    <div role="status">${!valid()?"Choose a working copy in the running engine.":data?.error || ""}</div>
    ${data?.reports.length?`<h3>Recent checks</h3>${data.reports.map(reportHtml).join("")}`:""}
    ${security?"":reviewInbox()}`;
}
export const checksSection=()=>active()?`<section id="project-checks">${checksHtml()}</section>`:"";
export function initProjectChecks(){
  acts["project-checks"]=b=>{
    mode=b.dataset.check==="security"?"security":"review";
    showPanel("changes");
    void load(false);
  };
  acts["scan-changes"]=()=>{if(active()&&!snapshot?.busy) void load(true);};
  acts["check-file"]=b=>{
    const file=$$(".diff-file").find(el=>el.dataset.file===b.dataset.path) as HTMLDetailsElement|undefined;
    if (!file) {b.textContent="File no longer in current changes"; return;}
    const line=Array.from(file.querySelectorAll<HTMLElement>(".dl.add")).find(row=>
      row.dataset.gutter===b.dataset.gutter &&
      row.closest<HTMLElement>(".hunk")?.dataset.staged===b.dataset.staged);
    file.open=true;
    const target=line ?? file.querySelector("summary");
    if(line) line.tabIndex=-1;
    target?.focus({preventScroll:true});
    target?.scrollIntoView({block:"center",inline:"nearest"});
  };
  document.addEventListener("input",event=>{
    const input=event.target as HTMLInputElement;
    if(input.id!=="review-filter")return;
    for(const row of $$(".review-pr")) row.hidden=!row.dataset.key?.includes(input.value.toLowerCase().trim());
  });
  for(const event of ["project-reset","worktree-reset"])on(event,()=>{snapshot=undefined;mode=undefined;++request;});
  on("rp",()=>{if(state.rpTab!=="changes")mode=undefined;});
}
