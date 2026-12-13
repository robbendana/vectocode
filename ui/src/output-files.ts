import { getLang } from "./i18n";
import {get,q} from "./api";
import { inTauri } from "./native";
import { state, toast } from "./state";
import { confirmBox } from "./overlays";

const say=(en:string,es:string)=>getLang()==="es"?es:en;

export async function saveProjectCopy(projectId:string,worktree:string,path:string) {
  const filename=path.split("/").at(-1)!;
  const scope=JSON.stringify([state.projectId,state.worktree,state.threadId]);
  const build=/\.(exe|msi|apk|aab|deb|appimage|dmg|pkg|bat|cmd|com|sh|ps1)$/i.test(path);
  const description=worktree+" · "+path+(build?"\nOnly run software you trust. Saving does not run or install it.":"");
  if(!await confirmBox(say("Save a copy?","¿Guardar una copia?"),description,say("Save a copy","Guardar una copia"))) return;
  const valid=()=>scope===JSON.stringify([state.projectId,state.worktree,state.threadId]) && projectId===state.projectId;
  if(!valid())return;
  try {
    if(inTauri()){
      const saved=await (window as any).__TAURI_INTERNALS__.invoke("save_project_copy",{projectId,worktree,path});
      if(saved) toast("Copy saved. The original is unchanged.");
      return;
    }
    const url="/api/media/stream"+q({project_id:projectId,worktree,path,download:"1"});
    const result=await get<{redacted?:boolean}>(`/api/projects/${encodeURIComponent(projectId)}/file-content${q({worktree,path})}`);
    if(result.redacted) throw Error("This file contains protected text.");
    if(!valid())return;
    const a=document.createElement("a");
    a.href=url;a.download=filename;
    document.body.append(a);a.click();a.remove();
  } catch(e) {toast(String((e as Error)?.message||e),true);}
}

export function fileActions(host:HTMLElement,projectId:string,worktree:string,path:string) {
  const save=document.createElement("button");
  save.type="button";save.className="btn-sec btn-sm";save.textContent=say("Save a copy","Guardar una copia");
  save.onclick=()=>void saveProjectCopy(projectId,worktree,path);
  host.append(save);
}

export async function inlineResult(wrap:HTMLElement,projectId:string,worktree:string,path:string,
    htmlPreview:(source:string)=>HTMLIFrameElement) {
  const status=document.createElement("span");status.setAttribute("role","status");status.textContent=say("Opening…","Abriendo…");wrap.append(status);
  try {
    const file=await get<{content:string;binary?:boolean;size?:number;redacted?:boolean}>(
      "/api/projects/"+encodeURIComponent(projectId)+"/file-content"+q({worktree,path}));
    if(!wrap.isConnected || projectId!==state.projectId || worktree!==state.worktree) return;
    const partial=(file.size??0)>524288;
    status.textContent=file.binary?"Binary file · "+(file.size??0).toLocaleString()+" bytes":
      file.redacted?"Sensitive text hidden":partial?"Preview · first 512 KiB":"";
    if(file.binary || file.redacted) return;
    const source=document.createElement("pre");source.tabIndex=0;
    if(!/\.(txt|md|markdown)$/i.test(path)) source.className="source";
    source.textContent=file.content;source.dir="auto";wrap.append(source);
    const tools=wrap.querySelector<HTMLElement>(".result-tools")!;
    if(!partial) {
      const copy=document.createElement("button");copy.textContent=say("Copy text","Copiar texto");copy.className="btn-ghost btn-sm";
      copy.onclick=async()=>{try{await navigator.clipboard.writeText(file.content);copy.textContent=say("Copied","Copiado");}catch{toast("Select the text to copy it.",true);}};
      tools.append(copy);
    }
    if(!partial && /\.html?$/i.test(path) && file.content.length<=200000) {
      const toggle=document.createElement("button");
      toggle.className="btn-ghost btn-sm";toggle.textContent=say("Preview","Vista previa");
      toggle.onclick=()=>{
        const old=wrap.querySelector("iframe");
        if(old) old.remove();else wrap.append(htmlPreview(file.content));
        source.hidden=!old;toggle.textContent=old?say("Preview","Vista previa"):say("Source","Código");
      };
      tools.append(toggle);
    }
  } catch {
    status.textContent=say("File unavailable or protected. Check this working copy.","Archivo no disponible o protegido. Revisa esta copia.");
    wrap.querySelector(".result-tools")?.remove();
  }
}
