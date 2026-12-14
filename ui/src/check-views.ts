import { spokenField } from "./field-mic";
import { esc, icon, lsGet } from "./dom";
import { state } from "./state";
import type { Worktree } from "./types";

export type Kind="security"|"review";
export type Finding={path:string;line:number;level:string;title:string;fix:string;staged:boolean;status?:string};
export type Report={id?:string;origin?:{threadId:string;model:string;gear:string};seal?:string;fixRequested?:boolean;at:number;checked:number;lines:number;total:number;skipped:number;findings:Finding[];
  area?:string;folder?:string;deep?:boolean;base?:string;number?:number;repo?:string;opinion?:{status:string;provider:string;model:string;effort:string}};
type Pull={number:number;title:string;author:string;updated:string;draft:boolean;merged:string|null;head:string;baseSha:string;
  branch:string;base:string;requested:boolean;team:boolean|null};
export type Inbox={repo?:string;login?:string;connected:boolean;partial?:boolean;teamsAvailable?:boolean;mergedAvailable?:boolean;pulls:Pull[]};
export type Detail={pull:Pull;body:string;files:{path:string;patch:string;added:number;removed:number}[];total:number;
  notes:{author:string;path:string;body:string}[];notesPartial:boolean;checks:{name:string;state:string}[]|null;checkCount?:number};
export type Rule={path:string;hash?:string;status:string;entries?:{name:string;status:string;reason:string;example?:string}[]};
export type Guard={enabled:boolean;desktop:boolean;preview:string[];log:{at:number;tool:string;decision:string}[]};
type Repo={project:string;worktree:string;at:number;open:number;total:number};
export type CheckState={
  kind:Kind; pid:string; wt:string; tab:string; query:string; filter:string; pane:string; selected:number; finding:number;
  area:string; reports:Report[]; copies:Worktree[]; models:string[]; repositories:Repo[]; inbox?:Inbox; rules?:Rule[]; guard?:Guard;
  pull?:Detail; section:string; busy:boolean; message:string; historyError:boolean; inboxError:boolean;
  loading:boolean; advice?:string; adviceId?:string; pending?:number; standalone?:boolean;
};

export const projects=()=>state.projects.filter(p=>!p.archived);
export const current=(s:CheckState)=>projects().find(p=>p.id===s.pid);
const when=(date:number|string)=>new Date(date).toLocaleString(undefined,{dateStyle:"medium",timeStyle:"short"}).replace(/\s(AM|PM)$/i,"\u00a0$1");
export const label=(r:Report)=>r.area==="pull"?`Pull request #${r.number}`:r.area==="commit"?`Commit ${r.base?.slice(0,9)}`:r.area==="tree"?r.folder||"Project files":"Recent changes";
const match=(s:CheckState,...fields:unknown[])=>fields.join(" ").toLowerCase().includes(s.query.toLowerCase().trim());
const option=(v:string,label:string,selected?:string)=>`<option value="${esc(v)}" ${selected===v?"selected":""}>${esc(label)}</option>`;
const line=(name:string,control:string)=>`<label class="ck-line"><span>${esc(name)}</span>${control}</label>`;
const field=(name:string,options:string)=>`<select name="${name}">${options}</select>`;
const tabs=(names:string[],active:string,action:string)=>`<nav class="ck-tabs">${names.map(name=>`<button data-act="${action}" data-key="${name}" aria-pressed="${name===active}">${name}</button>`).join("")}</nav>`;
const empty=(text:string)=>`<p class="ck-hint">${esc(text)}</p>`;
export const groups=["Recents","Authored by me","Needs my review","Needs my team’s review","Recently merged","Other open requests"];
export function preferences() {
  const prefs=lsGet("vc.review.groups",{compact:false,shown:groups.slice(1)});
  // Keep the user’s saved list visibility when the remainder group is renamed.
  return {...prefs,shown:prefs.shown.map(g=>g==="Open in this repository"?"Other open requests":g)};
}

export function frame(s:CheckState){
  const security=s.kind==="security";
  return `<aside class="ck-index">
    <header><h1>${security?"Security":"Code Review"}</h1>
      <button data-act="check-new">${icon("plus",15)}${security?"New scan":"New review"}</button></header>
    <div class="ck-scroll">
    ${tabs(security?["Scans","Findings","Repositories"]:["Pull requests","History","Rules"],s.tab,"check-tab")}
    <div class="ck-tools">
     <label class="ck-search">${icon("search",16)}<input type="search" id="review-filter" placeholder="${s.tab==="Pull requests"?"Search or paste link":"Search "+s.tab.toLowerCase()}" aria-label="Search ${s.tab}" autocomplete="off" spellcheck="false" value="${esc(s.query)}"></label>
     <button data-act="check-reload" title="Refresh" aria-label="Refresh">${icon("refresh",15)}</button>
     ${s.tab==="Pull requests"?`<button data-act="check-options" title="View options" aria-label="View options">${icon("filter",17)}</button>`:""}
    </div>
    ${s.tab==="Findings"?field("filter",["All findings","Open","High","Reviewed","Dismissed"].map(f=>option(f,f,s.filter)).join("")):""}
    <div id="ck-list"></div>
    </div>
    <footer><button data-act="project-checks" data-check="${security?"review":"security"}">${icon(security?"branch":"shield",15)}${security?"Code Review":"Security"}</button>
    <button data-act="nav" data-view="chat">${icon("back",15)}Back to chat</button></footer>
  </aside><section class="ck-detail" aria-label="Review details">
    <header><button class="ck-back" data-act="check-index">${icon("back",15)}${s.tab}</button>
      <span class="ell">${esc(current(s)?.name??"Choose a project")}${s.wt!=="main"?" · "+esc(s.wt):""}</span>
      <button data-act="nav" data-view="chat">Back to chat</button></header>
    <div class="ck-scroll"><article id="ck-body"></article></div>
  </section>`;
}

function requests(s:CheckState){
  const a=s.inbox;
  if(s.inboxError)return empty("Couldn’t load GitHub. Refresh to try again.");
  if(!a)return empty("Loading pull requests…");
  if(!a.connected)return empty(a.repo?"Sign in to GitHub for pull requests. Local reviews are available.":"No GitHub repository linked. You can still review local changes.")+`<button class="ck-link" data-act="gh-open-settings">GitHub settings</button>`;
  const opts=preferences();
  const link=s.query.match(/^https:\/\/github\.com\/([^/]+\/[^/]+)\/pull\/(\d+)(?:[/?#].*)?$/i);
  if(link&&link[1].toLowerCase()!==a.repo?.toLowerCase())return empty("This link belongs to another repository. Choose its project first.");
  const rows=a.pulls.filter(p=>link?p.number===Number(link[2]):match(s,p.title,p.author,"#"+p.number,p.branch));
  const seen=new Set<number>();
  const sections=groups.map((g,i)=>{
    if(!opts.shown.includes(g)&&!s.query)return "";
    const list=rows.filter((p,n)=>[n<5||!!s.query||opts.shown.length===1,!p.merged&&p.author.toLowerCase()===a.login?.toLowerCase(),!p.merged&&p.requested,!p.merged&&p.team,!!p.merged,!p.merged][i]).filter(p=>!seen.has(p.number));
    // Show a request in its first matching visible section only.
    if(!s.query)for(const p of list)seen.add(p.number);
    if(s.query&&i>0)return "";
    const unavailable=(i===3&&a.teamsAvailable===false)||(i===4&&a.mergedAvailable===false);
    return `<details class="ck-group" ${list.length||unavailable?"open":""}><summary>${s.query?"Matching requests":g} <small>${list.length}</small></summary>
     ${unavailable?empty("Some assignments or merged requests are unavailable."):""}
     ${list.map(p=>`<button class="ck-entry" data-act="check-pull" data-n="${p.number}" aria-pressed="${p.number===s.pull?.pull.number}">
       ${esc(p.title)}<small>#${p.number} · ${esc(p.author)}${p.draft?" · Draft":p.merged?" · Merged":""}${opts.compact?"":" · "+esc(when(p.updated))}</small></button>`).join("")||empty("No requests in this group.")}
     </details>`;
  }).join("");
  return `<small>${esc(a.repo)}</small>${link&&!rows.length?`<button class="ck-entry" data-act="check-pull" data-n="${Number(link[2])}">Open request #${Number(link[2])}</button>`:sections}
  ${a.partial?empty("Showing the 100 most recently updated open requests."):""}${!s.query?empty("Merges from the last 50 closed requests."):""}`;
}

export function list(s:CheckState):string{
  if(!current(s))return empty("Add a project to get started.");
  if(s.tab==="Pull requests")return requests(s);
  if(s.tab==="Rules")return `<h3>VectoCheck</h3>${s.rules?.filter(r=>match(s,r.path,r.status)).map(r=>
    `<button class="ck-entry" data-act="check-rule" data-n="${s.rules!.indexOf(r)}">${esc(r.path.split("/").pop())}<small>${esc(r.status)}</small></button>`).join("")||empty(!s.rules?"Rules unavailable.":s.query?"No matching rules.":"No project rules yet.")}`;
  if(s.tab==="Repositories")return projects().map(p=>{
    const copies=s.repositories.filter(r=>r.project===p.id);
    return (copies.length?copies:[{project:p.id,worktree:"main",at:0,total:0,open:0}]).filter(r=>match(s,p.name,r.worktree,p.path)).map(r=>`<button class="ck-entry" data-act="check-project" data-pid="${esc(p.id)}" data-wt="${esc(r.worktree)}">
      ${esc(p.name)} · ${esc(r.worktree)}<small>${r.at?esc(when(r.at))+" · "+r.open+" open in last scan":"No recent scan"}</small></button>`).join("");
  }).join("")||empty("No matching projects.");
  const findings=s.tab==="Findings";
  const items=s.reports.map((r,i)=>findings?r.findings.map((f,j)=>{
    const status=f.status||"open";
    if(!["All findings",f.level,status[0].toUpperCase()+status.slice(1)].includes(s.filter)||!match(s,f.path,f.title,f.level,status))return "";
    return `<button class="ck-entry" data-act="check-report" data-n="${i}" data-f="${j}" aria-pressed="${s.selected===i&&s.finding===j}">${esc(f.title)}
      <small>${esc(f.level)} · ${esc(status)} · ${esc(f.path)} · ${esc(when(r.at))}</small></button>`;
  }).join(""):match(s,label(r),r.opinion?.model,when(r.at),current(s)?.name)?`<button class="ck-entry" data-act="check-report" data-n="${i}" aria-pressed="${i===s.selected&&s.pane==="report"}">
    ${esc(label(r))}<small>${esc(when(r.at))} · ${r.total?r.total+" to review":r.lines?"No matches":"No lines checked"}</small></button>`:"").join("");
  const history=s.loading?"Loading history…":s.historyError?"History unavailable. Try refreshing.":s.query?"No matches.":findings?"No findings in this view.":"Your latest checks will appear here.";
  return `<small>${esc(current(s)?.name)} · ${esc(s.wt)}</small>${items||empty(history)}
    ${s.kind==="security"?`<button class="ck-guard" data-act="check-guard">VectoCheck tool guard<small>${s.guard?s.guard.enabled?"On":"Off":"Details"} ${icon("chev",12)}</small></button>`:""}`;
}

function setup(s:CheckState){
  const sec=s.kind==="security", pr=s.area==="pull"?s.pull?.pull:null;
  const copies=new Map([["main","Main folder"],...s.copies.filter(w=>!w.isMain).map(w=>[w.name,w.branch||w.name] as [string,string])]);
  if(!copies.has(s.wt))copies.set(s.wt,s.wt);
  const areas=sec?[["tree","Project files"],["folder","One folder"],["changes","Recent changes"],["commit","One commit"]]:[["changes","Recent changes"],["commit","One commit"]];
  const targets=state.providers.filter(p=>["codex","claude"].includes(p.id)&&p.installed&&p.authenticated).flatMap(p=>p.models.map(m=>option(JSON.stringify({provider:p.id,model:m}),`${p.modelItems?.find(i=>i.id===m)?.label??m} · ${p.name}`))).join("");
  return `<h2>${pr?"Review request #"+pr.number:sec?"New scan":"New review"}</h2>
    <p>${sec?"Check for common risks before sharing your project.":"Check for unfinished work, debugging code, merge conflicts and tests that may be skipped."}</p>
    <form id="ck-form">
     <div class="ck-lines">
      ${pr?`<h3>${esc(pr.title)}</h3><p>${esc(pr.branch)} → ${esc(pr.base)}</p>`:
      line("Project",field("project",projects().map(p=>option(p.id,p.name,s.pid)).join("")))+
      line("Working copy",field("copy",Array.from(copies,([v,t])=>option(v,t,s.wt)).join("")))+
      line("What to check",field("area",areas.map(([v,t])=>option(v,t,s.area)).join("")))}
      ${s.area==="folder"||s.area==="commit"?line(s.area==="folder"?"Folder from project root":"Commit ID",`<input class="field" name="scope" maxlength="512" required autocomplete="off" spellcheck="false" placeholder="${s.area==="folder"?"src":"7 or more characters"}">`):""}
      ${["tree","folder"].includes(s.area)?line("Scan depth",field("depth",option("standard","Standard")+option("deep","Extended"))):""}
     </div>
     <h3>Second opinion</h3>
     <p>${sec?"A model can explain the warnings and suggest what to fix first.":"A model can explain what might break and what to test."}</p>
     <div class="ck-lines">
      ${line("Model",field("reviewer",option("","Local checks only")+targets+s.models.map(m=>option(JSON.stringify({provider:"local",model:m}),m+" · Local")).join("")))}
      <button type="button" class="ck-link" data-act="check-models">Find local models</button>
      <div id="ck-model" hidden>
       ${line("Reasoning",field("effort",option("low","Low")+option("medium","Medium","medium")+option("high","High")))}
       ${spokenField("Anything to focus on?", `<textarea id="check-context" name="context" class="field" maxlength="1200" rows="2" placeholder="Optional"></textarea>`, { id: "check-context" })}
       <p>${sec?"Only warning categories, counts and your note go to the model. No request if there are no warnings.":"Sends up to 12,000 characters of the masked change and your note. Check changes for private data first."} Provider usage may apply.</p>
      </div>
     </div>
     <div class="ck-actions"><button type="submit" class="btn-cta" ${!current(s)||state.demo||s.busy?"disabled":""}>${sec?"Start scan":pr?"Review pull request":"Review changes"}</button>
     ${sec&&s.area==="tree"?`<button type="button" data-act="scan-changes" ${!current(s)||state.demo||s.busy?"disabled":""}>Scan changes only</button>`:""}</div>
     <details><summary>What’s included</summary>
     <p>${sec?"Checks for private key markers, disabled certificate checks, network exposure and broad workflow permissions. ":""}${["tree","folder"].includes(s.area)?"Standard checks up to 500 paths and 8 MiB of text. Extended checks up to 3,000 and 32 MiB. Files over 512 KiB, protected files and binary files are skipped. Git ignores are respected.":"Local rules check added lines in available patches. Untracked files and protected or binary content are excluded."} A check can miss issues. No tests run or files change.</p></details>
    </form>`;
}

function report(s:CheckState,r:Report){
  const advice=s.adviceId===r.id?s.advice:null;
  const opinion=r.opinion;
  const ready=r.lines>0;
  const open=r.findings.filter(f=>!f.status||f.status==="open");
  const target=state.threads.find(t=>!t.archived&&t.id===r.origin?.threadId&&t.projectId===s.pid&&(t.worktree||"main")===s.wt);
  const canFix=!!(target&&r.id&&r.seal&&!r.fixRequested&&open.length&&target.gear!=="VectoHive"&&target.model===r.origin?.model);
  const fix=(index:number)=>`<button class="ck-link" data-act="check-fix" data-n="${index}" ${target?.status==="running"?"disabled":""}>${icon("reply",14)}${index<0?"Fix all open findings":"Fix in chat"}</button>`;
  const jump=s.pid===state.projectId&&s.wt===state.worktree&&(r.area||"changes")==="changes";
  return `<small>${esc(label(r))} · ${esc(when(r.at))}</small>
    <h2>${!ready?"No text to check":r.total?`${r.total} ${r.total===1?"item":"items"} to review`:"No matches in the checked lines"}</h2>
    <p>${r.checked} files checked · ${r.lines.toLocaleString()} lines · ${r.skipped} skipped</p>
    ${!ready?empty("Try a different scope. This result gives no assurance about unchecked files."):!r.total?empty("These checks can miss problems. Test the affected behavior before sharing."):r.total>r.findings.length?empty("Showing up to 100 findings, with high priority first."):""}
    ${opinion?`<h3>Second opinion</h3><small>${esc(opinion.model)} · ${esc(opinion.provider)} · ${esc(opinion.effort)}${opinion.status==="simulated"?" · Simulated":""}</small>
    <p class="ck-prose">${esc(advice||(opinion.status==="unavailable"?"The selected model was unavailable. Your local results are saved.":opinion.status==="no-evidence"?"No eligible evidence to send. No model call made.":"Model feedback was shown for this run only."))}</p>`:""}
    ${r.id&&open.length?canFix?`<div class="ck-actions">${open.length>1&&s.finding<0?fix(-1):""}<small>${esc(target!.title)} · ${esc(target!.model)} · ${target?.status==="running"?"Busy":"Uses your plan"}</small></div>`:
       empty(r.fixRequested?"Fix requested. Check the original chat and run this check again after edits.":"To request a fix, recheck from a matching Spark or Director chat with the revision open locally."):""}
    ${r.findings.map((f,i)=>{
      if(s.finding!==-1&&s.finding!==i)return "";
      const file=`${esc(f.path)} · line ${f.line}${f.staged?" · staged":""}`;
      return `<section class="ck-issue"><small>${f.level==="High"?"High priority":"Check this"} · ${esc(f.status||"open")}</small>
       <h3>${esc(f.title)}</h3><p>${esc(f.fix)}</p>
       <div class="ck-actions ck-location">${jump?`<button class="ck-link" data-act="check-file" data-n="${i}">${file}</button>`:`<small>${file}</small>`}
       ${canFix&&open.includes(f)?fix(i):""}</div>
       ${r.id?line("Decision",`<select name="decision" data-n="${i}">${["open","reviewed","dismissed"].map(v=>option(v,v[0].toUpperCase()+v.slice(1),f.status)).join("")}</select>`):""}</section>`;
    }).join("")}
    <details><summary>Coverage and limits</summary><p>${r.area==="tree"?`${r.deep?"Extended":"Standard"} scan of local project text. Ignored and protected files, links, binaries and large files may be excluded.`:"Added lines in available text patches. Skipped files may include untracked, protected or binary content."}
    ${r.area==="pull"?"Up to 100 files and 512,000 bytes of patches.":""} ${esc(r.base)}. Results reflect this run only. Recheck after edits.</p></details>
    <button class="ck-link" data-act="check-new">${s.kind==="security"?"New scan":"New review"}</button>`;
}

function pullDetail(s:CheckState,d:Detail){
 const p=d.pull;
 const body=s.section==="Files"?`<p>${d.files.length} of ${d.total} files shown. Protected files and unavailable patches are omitted.</p>${d.files.map(f=>`<details><summary>${esc(f.path)} · +${f.added} −${f.removed}</summary>${f.patch?`<pre>${esc(f.patch)}</pre>`:empty("Patch unavailable.")}</details>`).join("")}`:
 s.section==="Comments"?`${d.notesPartial?empty("Some comments could not be shown."):""}${d.notes.map(n=>`<h3>${esc(n.author)} <small>${esc(n.path)}</small></h3><p class="ck-prose">${esc(n.body)}</p>`).join("")||empty("No comments returned.")}`:
 s.section==="Checks"?!d.checks?empty("Check results unavailable."):`<p>${d.checks.length} of ${d.checkCount??d.checks.length} checks shown</p>${d.checks.map(c=>`<div class="ck-line">${esc(c.name)}<small>${esc(c.state)}</small></div>`).join("")}`:
 `<p class="ck-prose">${esc(d.body||"No description provided.")}</p>
 <div class="ck-lines"><div class="ck-line">Changed files<small>${d.total}</small></div><div class="ck-line">Checks passed<small>${d.checks?d.checks.filter(c=>c.state==="success").length+" of "+(d.checkCount??d.checks.length):"Unavailable"}</small></div></div>
 <button class="btn-cta" data-act="check-this-pull">Review this change</button>`;
 return `<small>${esc(p.author)} · #${p.number} · ${esc(p.branch)} → ${esc(p.base)}</small><h2>${esc(p.title)}</h2>
 ${tabs(["Overview","Files","Comments","Checks"],s.section,"check-section")}${body}`;
}

function ruleDetails(s:CheckState){
 const r=s.rules?.[s.selected];
 if(!r)return `<h2>Project rules</h2><p>VectoCheck checks saved rules locally after agent edits. Store rules as .air files in the project’s .vectocheck folder. Select a rule to see its result.</p>`;
 return `<small>VectoCheck · ${esc(r.path)}</small><h2>${esc(({verified:"Rule verified",refuted:"An example breaks this rule",invalid:"Rule needs correction",limit:"Only the first eight files were checked"} as Record<string,string>)[r.status]||"Couldn’t verify this rule")}</h2>
 <p>This checks the rule itself. Tests still need to show that your app follows it.</p>
 ${r.entries?.map(e=>`<details><summary>${esc(e.name)} · ${esc(e.status)}</summary><p>${esc(e.reason)}</p>${e.example?`<pre>${esc(e.example)}</pre>`:""}</details>`).join("")||""}
 <details><summary>Technical details</summary><p>${esc(r.hash)} · Up to eight files, eight functions each, 16 KiB per file. No project scripts are run.</p></details>`;
}

export function body(s:CheckState):string{
 if(s.busy)return `<h2>${s.kind==="security"?"Checking project files…":"Reviewing changes…"}</h2><p>${esc(s.message)}</p>`;
 if(s.pane==="guard"){
  const g=s.guard;
  if(!g)return empty("Tool guard unavailable. Refresh to retry.");
  return `<h2>VectoCheck tool guard</h2><p>Add a second check to built-in browser and computer tools across this desktop profile. Other tools are outside this policy. Existing permissions still apply.</p>
   <h3>Offline preview</h3>
   <div class="ck-lines">${["Read a browser page","Click in the browser","Use a saved browser login"].map((text,i)=>`<div class="ck-line">${text}<small>${esc(g.preview[i])}</small></div>`).join("")}</div>
   <button class="btn-cta" data-act="check-toggle" ${g.desktop?"":"disabled"}>${g.enabled?"Turn off":"Turn on"}</button>
   ${g.desktop?empty("Confirm in the desktop dialog."):empty("Open the desktop app to change this policy.")}
   <details><summary>Recent policy decisions</summary>${g.log.map(l=>`<p>${esc(when(l.at))} · ${esc(l.tool)} · ${esc(l.decision)}</p>`).join("")||empty("No decisions recorded.")}</details>`;
 }
 if(s.pane==="preferences"){
  const opts=preferences();
  const toggle=(v:string,active:boolean)=>`<button data-act="check-pref" data-key="${esc(v)}" class="ck-line" aria-pressed="${active}">${esc(v)}${active?icon("check",16):""}</button>`;
  return `<h2>View options</h2><div class="ck-lines">${toggle("Compact",opts.compact)}${toggle("Detailed",!opts.compact)}</div><h3>Show in Code Review</h3>${groups.map(g=>toggle(g,opts.shown.includes(g))).join("")}`;
 }
 if(s.pane==="rules")return ruleDetails(s);
 if(s.pane==="pull")return s.pull?pullDetail(s,s.pull):empty("Loading pull request…");
 if(s.pane==="report"&&s.reports[s.selected])return report(s,s.reports[s.selected]);
 if(!current(s)||state.demo)return empty("Open a project in the running engine to get started.");
 return setup(s);
}
