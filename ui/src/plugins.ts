import { spokenField } from "./field-mic";
import "./plugins.css";
import { acts } from "./actions";
import { ApiError, get, post, q } from "./api";
import { loadCommands } from "./data";
import { esc, icon } from "./dom";
import { askText, confirmBox } from "./overlays";
import { activeProject, emit, on, state, toast } from "./state";
import { insertPluginDraft } from "./composer";

interface Entry { name: string; description: string; prompt: string }
interface Manifest {
  format: number; id: string; name: string; description?: string;
  commands?: Entry[]; skills?: Entry[];
}
type PluginScope = "workspace" | "project";
interface Installed { scope: PluginScope; excluded: boolean; manifest: Manifest; revision: string; enabled: boolean }
interface Editor { scope: PluginScope; source: string; previous?: Installed; preview?: Manifest; error?: string; simple?: boolean }
const endpoint = "/api/extensions/plugins";
const limit = 65536;
let owner: string | null = null;
let rows: Installed[] = [];
let selected = "";
let shownScope: PluginScope = "workspace";
let editor: Editor | undefined;
let loading = false;
let saving = false;
let error = "";
let epoch = 0;
let request = 0;
// A delayed draft belongs to the exact invocation of this dialog. Reopening
// the same plugin in the same conversation must not revive a canceled request.
let invocation = 0;
export function cancelPluginDraft(): void { ++invocation; }

const scopeName = (scope: PluginScope) => scope === "workspace" ? "Workspace" : "This project · " + (activeProject()?.name ?? "");
function scopeIntro(scope: PluginScope): string {
  if (scope === "workspace") {
    return "Applies to all current and future projects and No project in this workspace. Projects can opt out. No command is run automatically.";
  }
  return "Only this project on this device can use this plugin. Nothing is written into its repository.";
}

function sameProject(pid: string, start: number): boolean {
  return owner === pid && (state.projectId || "default") === pid && epoch === start;
}
function show(): void { if (state.view === "extensions" && state.extTab === "plugins") emit("plugins"); }
function switchProject(): void {
  const next = state.projectId || "default";
  if (next === owner) return;
  ++epoch;
  ++request;
  owner = next;
  selected = error = "";
  shownScope = "workspace";
  loading = saving = false;
  rows = [];
  editor = undefined;
}
async function refresh(): Promise<void> {
  switchProject();
  const pid = owner, start = epoch, next = ++request;
  if (!pid) return;
  loading = true;
  try {
    const result = await get<{ plugins: Installed[] }>(endpoint + q({ project_id: pid }));
    if (!sameProject(pid, start) || request !== next) return;
    if (!Array.isArray(result?.plugins)) throw new Error("Plugin support requires a connected local engine.");
    rows = result.plugins;
    error = "";
  } catch (e) {
    if (!sameProject(pid, start) || request !== next) return;
    error = (e as Error).message;
  }
  if (sameProject(pid, start) && request === next) { loading = false; show(); }
}

function validate(source: string): Manifest {
  if (new TextEncoder().encode(source).length > limit) throw new Error("Choose a JSON bundle up to 64 KiB.");
  let m: Manifest;
  try { m = JSON.parse(source); } catch { throw new Error("Check the JSON syntax before reviewing."); }
  const slug = (s: unknown) => typeof s === "string" && /^[a-z][a-z0-9-]{0,35}$/.test(s);
  if (!m || m.format !== 1 || !slug(m.id) || typeof m.name !== "string" || !m.name.trim() ||
    (m.description !== undefined && typeof m.description !== "string") ||
    Object.keys(m).some((key) => !["format","id","name","description","commands","skills"].includes(key))) {
    throw new Error("Use format 1, a name, and a lowercase ID starting with a letter. Only commands and skills are supported.");
  }
  if ((m.commands !== undefined && !Array.isArray(m.commands)) || (m.skills !== undefined && !Array.isArray(m.skills))) {
    throw new Error("Commands and skills must be lists.");
  }
  const items = [...(m.commands ?? []), ...(m.skills ?? [])];
  if (!items.length || items.length > 32) throw new Error("Add between 1 and 32 commands or skills.");
  const names = new Set<string>();
  for (const item of items) {
    if (!item || !slug(item.name) || names.has(item.name) || typeof item.description !== "string" ||
      !item.description.trim() || typeof item.prompt !== "string" || !item.prompt.trim() ||
      /^[!/]/.test(item.prompt.trim()) || item.prompt.trim() === "?" ||
      Object.keys(item).some((key) => !["name","description","prompt"].includes(key))) {
      throw new Error("Each entry needs a unique lowercase name, description and plain prompt. Scripts and shell commands are not supported.");
    }
    names.add(item.name);
  }
  return m;
}

const initial = (): Manifest => ({
  format: 1, id: "release", name: "Release review", description: "Prepare a release checklist.",
  commands: [{ name: "check", description: "Review a change", prompt: "Check $ARGUMENTS for regressions. List the evidence and any open questions." }],
});
function useButton(m: Manifest, entry: Entry): string {
  return `<button class="btn-cta btn-sm" data-act="plugin-use" data-id="${esc(m.id)}" data-entry="${esc(entry.name)}">Use in chat ${icon("up",15)}</button>`;
}
function details(m: Manifest, enabled = false): string {
  return `<p class="plugin-description">${esc(m.description || m.name)}</p>` +
    (["commands", "skills"] as const).flatMap((kind) => (m[kind] ?? []).map((entry) =>
      `<div class="hrow stack plugin-entry"><div class="txt"><div class="t">${kind === "skills" ? "Skill" : "Command"} · /${esc(m.id)}:${esc(entry.name)}</div>
      <div class="s">${esc(entry.description)}</div></div>
      <div style="white-space:pre-wrap;overflow-wrap:anywhere">${esc(entry.prompt)}</div>
      ${enabled ? useButton(m,entry) : ""}</div>`)).join("");
}
function editorHtml(ed: Editor): string {
  const m = ed.preview;
  const simple = ed.simple && !m ? JSON.parse(ed.source) as Manifest : undefined;
  const field = (label: string, key: string, value: string, wide=false) =>
    wide ? spokenField(label, `<textarea class="field" id="plugin-${key}" rows="4">${esc(value)}</textarea>`, { id: `plugin-${key}`, local: true }) :
    `<label>${label}<input class="field" id="plugin-${key}" value="${esc(value)}"></label>`;
  const scope = ed.previous ? `<b>${esc(scopeName(ed.scope))}</b>` :
    `<label>Available in <select id="plugin-scope" class="field">
       <option value="workspace" ${ed.scope==="workspace"?"selected":""}>Workspace</option>
       ${owner!=="default"?`<option value="project" ${ed.scope==="project"?"selected":""}>${esc(scopeName("project"))}</option>`:""}
     </select></label>`;
  const body = m ? `<div class="set-group-title">Review ${esc(m.name)} · ${esc(m.id)}</div>${details(m)}
    <p class="s">Saving ${ed.previous ? "replaces the previous version and turns it off" : "keeps this plugin off until you enable it"}. Only enable prompts you trust.</p>` :
    simple ? `${field("Plugin name","name",simple.name)}${field("Plugin ID","id",simple.id)}
      ${field("Description","description",simple.description ?? "")}
      ${field("Command name","command",simple.commands![0].name)}
      ${field("Command description","summary",simple.commands![0].description)}
      ${field("Instructions","prompt",simple.commands![0].prompt,true)}
      <p class="s">Use $ARGUMENTS for the words after your command. Add more commands or reusable skills in JSON.</p>` :
    `${spokenField("Plugin JSON", `<textarea class="field mono" spellcheck="false" id="plugin-source" rows="14">${esc(ed.source)}</textarea>`, { id: "plugin-source", local: true })}
      <p class="s">Format 1 supports commands and skills with a name, description and prompt. Keep credentials out of the bundle.</p>`;
  return `<div class="hline-card plugin-editor"><div class="hrow stack" style="align-items:stretch">${scope}<p class="s">${esc(scopeIntro(ed.scope))}</p>${body}
    ${ed.error ? `<div role="alert">${esc(ed.error)}</div>` : ""}
    <div class="btn-row">${m ? `<button class="btn-cta" data-act="plugin-save" ${saving ? "disabled" : ""}>${ed.previous ? "Save and disable" : "Save disabled"} · ${ed.scope==="workspace"?"Workspace":"This project"}</button>
      <button class="btn-sec" data-act="plugin-edit">Edit</button>` :
      `<button class="btn-cta" data-act="plugin-review">Review plugin</button>
       ${simple ? '<button class="btn-sec" data-act="plugin-json">Edit JSON</button>' : ""}`}
      <button class="btn-ghost" data-act="plugin-cancel">Cancel</button></div></div></div>`;
}
function pluginRows(entries: Installed[], title: string, inherited = false): string {
  const project=activeProject()?.name;
  return `<section class="plugin-group">
    <h3>${esc(title)} <span>${entries.length}</span></h3>${entries.length ? entries.map((x) => {
      const m=x.manifest;
      const id=esc(m.id);
      const entries=[...(m.commands??[]),...(m.skills??[])];
      const first=entries[0];
      const available=x.enabled && !x.excluded;
      const expanded=selected===m.id;
      const status=!x.enabled ? "Disabled" : x.excluded && inherited ? "Disabled here" : "Enabled";
      const exception=x.excluded?`Disabled in ${project}.`:inherited?`${project} follows the workspace setting.`:"";
      return `<div class="plugin-item">
        <button class="plugin-line" data-act="plugin-open" data-id="${id}" aria-expanded="${expanded}">
          ${icon("chev",14)}<strong>${esc(m.name)}</strong>${first ? `<code>/${id}:${esc(first.name)}</code>` : ""}
          <span>${status==="Enabled"?icon("check",14):""}${status}</span>
        </button>
        ${expanded ? `<div class="plugin-expanded">
          ${details(m,available && entries.length>1)}
          ${exception ? `<p class="plugin-help">${esc(exception)}</p>` : ""}
          <div class="btn-row">${available && entries.length===1 ? useButton(m,first) : ""}${inherited ?
            `<button class="btn-sec" data-act="plugin-override" data-id="${id}">${x.excluded?"Restore inheritance":"Disable here"}</button>` :
            `<button class="btn-sec" data-act="plugin-toggle" data-id="${id}">${x.enabled?"Disable":"Enable"}${x.scope==="workspace"?" for workspace":""}</button>
             <button class="btn-sec" data-act="plugin-edit" data-id="${id}">Edit JSON</button>
             <button class="btn-sec" data-act="plugin-export" data-id="${id}">Export JSON</button>
             <button class="btn-ghost btn-danger" data-act="plugin-remove" data-id="${id}">Remove</button>`}
          </div></div>` : ""}
      </div>`;
    }).join("") : '<p class="plugin-help">No plugins saved here yet.</p>'}</section>`;
}

export function pluginsHtml(): string {
  switchProject();
  const project = activeProject();
  if (owner !== "default" && (!project || project.archived)) return '<p class="view-lead">Reopen the project to manage its plugins.</p>';
  const toolbar = `<div class="plugin-header"><h2>${editor ? editor.preview ? "Review plugin" : editor.previous ? "Edit plugin" : "Create plugin" : "Plugins"}</h2>
    ${!editor && !error && !loading ? `<div class="btn-row">
      <button class="btn-sec" data-act="plugin-import">Import JSON</button>
      <input hidden id="plugin-file" type="file" accept=".json,application/json">
      <button class="btn-cta" data-act="plugin-create">${icon("plus",16)} Create plugin</button></div>` : ""}
    </div>${!editor ? `<p class="plugin-help">Commands and skills prepare an editable draft. Manage tool permissions in <button type="button" class="plugin-link" data-act="ext-tab" data-tab="access">Model access</button>.</p>` : ""}`;
  const controls = `<div class="plugin-scopes" role="group" aria-label="Plugin scope">
    <button data-act="plugin-scope" aria-pressed="${shownScope==="workspace"}" data-scope="workspace">${icon("monitor",15)} Workspace</button>
    ${project ? `<button data-act="plugin-scope" aria-pressed="${shownScope==="project"}" data-scope="project">${icon("folder",15)} This project · ${esc(project.name)}</button>` : ""}
    </div><p class="plugin-help">${shownScope==="workspace"?
      "Applies to every project in this workspace, including future projects and chats without a project.":
      `Local plugins apply only to ${esc(project?.name)}. Disable inherited plugins here without changing other projects.`}</p>`;
  const workspace=rows.filter(x=>x.scope==="workspace");
  const local=rows.filter(x=>x.scope==="project");
  let body=controls+(shownScope==="workspace" ? pluginRows(workspace,"Workspace plugins") :
    pluginRows(local,"Only in "+project?.name)+pluginRows(workspace,"Inherited from workspace",true))+
    '<button class="btn-ghost btn-sm" data-act="plugin-refresh">Refresh plugins</button>';
  if(loading)body='<p role="status">Reading local plugins…</p>';
  if(error)body=`<p role="alert">${esc(error)}</p><button class="btn-sec btn-sm" data-act="plugin-refresh">Retry</button>`;
  if(editor)body=editorHtml(editor);
  return `<div class="plugin-manager">${toolbar}${body}</div>`;
}

async function change(action: string, manifest: Manifest, previous?: Installed): Promise<void> {
  const pid = owner, start = epoch;
  if (!pid || saving || !sameProject(pid,start)) return;
  const scope = previous?.scope ?? editor?.scope;
  if (!scope) return;
  saving = true;
  try {
    await post(endpoint, { projectId: pid, scope, action, id: manifest.id, expectedRevision: previous?.revision,
      ...(action === "save" ? { manifest } : {}) });
    if (!sameProject(pid, start)) return;
    editor = undefined;
    selected = action === "remove" ? "" : manifest.id;
    if (action==="save") shownScope=scope;
    toast(({save:"Saved disabled. Review and enable when ready.",enable:"Plugin enabled.",disable:"Plugin disabled.",exclude:"Disabled for this project.",inherit:"Project follows the workspace setting.",remove:"Plugin removed."} as Record<string,string>)[action]);
    await Promise.all([refresh(),loadCommands()]);
  } catch (e) {
    if (!sameProject(pid, start)) return;
    const msg = (e as Error).message;
    if (editor) { editor.error=msg; show(); }
    else toast(msg,true);
    if (e instanceof ApiError && e.status === 409) await refresh();
  } finally {
    if (sameProject(pid,start)) { saving=false; show(); }
  }
}
function edited(input: HTMLTextAreaElement | HTMLInputElement): void {
  if (!editor || !input.id.startsWith("plugin-") || editor.preview) return;
  if (input.id==="plugin-source") { editor.source=input.value; return; }
  if (!editor.simple) return;
  const m = JSON.parse(editor.source) as Manifest;
  const c=m.commands![0];
  switch(input.id){
    case "plugin-id": m.id=input.value; break;
    case "plugin-name": m.name=input.value; break;
    case "plugin-description": m.description=input.value; break;
    case "plugin-command": c.name=input.value; break;
    case "plugin-summary": c.description=input.value; break;
    case "plugin-prompt": c.prompt=input.value; break;
  }
  editor.source=JSON.stringify(m,null,2);
}
export function initPlugins(): void {
  const find = (btn: HTMLElement) => rows.find(x=>x.manifest.id===btn.dataset.id);
  on("nav",()=>{ cancelPluginDraft(); switchProject(); if (state.view==="extensions") void refresh(); });
  on("plugins-updated",()=>{ if (state.view==="extensions" && !saving) void refresh(); });
  document.addEventListener("input",(e)=>{if(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement)edited(e.target);});
  document.addEventListener("change", async (e)=>{
    const input=e.target as HTMLInputElement;
    if (input.id==="plugin-scope" && editor && !editor.previous && !saving) {
      editor.scope = input.value==="project" && owner!=="default" ? "project" : "workspace";
      show();
      return;
    }
    if (input.id!=="plugin-file") return;
    const file=input.files?.[0],pid=owner,start=epoch;
    input.value="";
    if (!file || !pid) return;
    if (file.size>limit) {toast("Choose a JSON bundle up to 64 KiB.",true);return;}
    try {
      const source=await file.text();
      if (!sameProject(pid,start)||state.view!=="extensions"||state.extTab!=="plugins"||editor)return;
      const m=validate(source);
      if (rows.some(x=>x.manifest.id===m.id)) {toast("That ID already exists. Open its JSON editor to replace it explicitly.",true);return;}
      editor={scope:"workspace",source,preview:m}; show();
    } catch (err) {if (sameProject(pid,start)) toast((err as Error).message,true);}
  });
  acts["plugin-scope"]=(b)=>{shownScope=b.dataset.scope==="project" && owner!=="default" ? "project" : "workspace";show();};
  acts["plugin-refresh"]=()=>refresh();
  acts["plugin-create"]=()=>{editor={scope:"workspace",simple:true,source:JSON.stringify(initial(),null,2)};show();};
  acts["plugin-import"]=()=>document.getElementById("plugin-file")?.click();
  acts["plugin-open"]=(b)=>{selected=selected===b.dataset.id?"":b.dataset.id!;show();};
  acts["plugin-json"]=()=>{if(editor)editor.simple=false;show();};
  acts["plugin-review"]=()=>{
    if(!editor)return;
    try{
      const m=validate(editor.source);
      if (editor.previous ? editor.previous.manifest.id!==m.id : rows.some(x=>x.manifest.id===m.id))
        throw new Error(editor.previous?"Keep the original ID when editing.":"That ID is already in use. Choose another ID.");
      editor.preview=m;editor.error="";
    }catch(e){editor.error=(e as Error).message;}
    show();
  };
  acts["plugin-cancel"]=()=>{if(!saving){editor=undefined;show();}};
  acts["plugin-edit"]=(b)=>{
    if(saving)return;
    const prev=find(b);
    if(prev)editor={scope:prev.scope,previous:prev,source:JSON.stringify(prev.manifest,null,2)};
    else if(editor)editor.preview=undefined;
    show();
  };
  acts["plugin-save"]=async()=>{if(editor?.preview)await change("save",editor.preview,editor.previous);};
  acts["plugin-toggle"]=async(b)=>{
    const x=find(b),pid=owner,start=epoch;
    if(!x||!pid)return;
    if(x.scope==="workspace"){
      const verb=x.enabled?"Disable":"Enable";
      const ok=await confirmBox(verb+" for this workspace?",`${verb} ${x.manifest.name} across this workspace, including No project and future projects? Individual project exclusions stay in place.`,verb+" for workspace");
      if(!ok||!sameProject(pid,start))return;
    }
    await change(x.enabled?"disable":"enable",x.manifest,x);
  };
  acts["plugin-override"]=async(b)=>{
    const x=find(b);
    if(x?.scope==="workspace" && owner!=="default")await change(x.excluded?"inherit":"exclude",x.manifest,x);
  };
  acts["plugin-remove"]=async(b)=>{
    const x=find(b),start=epoch,pid=owner;
    if(x && pid && await confirmBox("Remove this plugin?",`Remove ${x.manifest.name} from ${x.scope==="workspace"?"all projects in this workspace":activeProject()?.name}? Previously sent chats and exported copies stay intact.`,"Remove") && sameProject(pid,start))
      await change("remove",x.manifest,x);
  };
  acts["plugin-export"]=(b)=>{
    const x=find(b); if(!x)return;
    const url=URL.createObjectURL(new Blob([JSON.stringify(x.manifest)],{type:"application/json"}));
    const a=document.createElement("a");a.download=x.manifest.id+".json";a.href=url;a.click();
    setTimeout(()=>URL.revokeObjectURL(url),1000);
  };
  acts["plugin-use"]=async(b)=>{
    const x=find(b),pid=owner,start=epoch,thread=state.threadId,copy=state.worktree;
    if(!x?.enabled||x.excluded||!pid)return;
    const token=++invocation;
    const m=x.manifest;
    const item=[...(m.commands??[]),...(m.skills??[])].find(v=>v.name===b.dataset.entry);
    if(!item)return;
    const current=()=>token===invocation&&sameProject(pid,start)&&state.threadId===thread&&state.worktree===copy&&state.view==="extensions"&&state.extTab==="plugins";
    const args=item.prompt.includes("$ARGUMENTS")?await askText(item.description,"Details for this request",{multiline:true,okLabel:"Prepare draft"}):"";
    if(args===null||!current())return;
    try{
      const result=await post("/api/commands/execute",{input:`/${m.id}:${item.name} ${args}`.trim(),projectId:pid,threadId:thread,worktree:copy});
      if(!current())return;
      if(result.kind!=="plugin_draft"||result.data?.revision!==x.revision)throw new Error("The plugin changed. Refresh Plugins and review its current version.");
      insertPluginDraft(result.data.draft);
    }catch(e){if(current())toast((e as Error).message,true);}
  };
}
