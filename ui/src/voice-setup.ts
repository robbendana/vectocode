import { get, post } from "./api";
import { esc } from "./dom";
import { inTauri } from "./native";
import { state, toast } from "./state";
import { saveVoiceConfig, refreshVoice, canSetupVoice } from "./voice";
import { transferSize, type Packs, type Name } from "./local-voice";
import "./voice-setup.css";

export async function offerSpeech() {
  const fresh = () => inTauri() && state.live && !state.demo && !state.threads.length &&
    state.view==="chat" && canSetupVoice() && !document.querySelector("dialog[open]") &&
    !document.querySelector<HTMLTextAreaElement>("#prompt")?.value;
  if (!fresh()) return;
  const status = await get<Packs>("/api/voice/packs").catch(()=>null);
  if (!status?.needsSetup || !fresh()) return;
  const choices = [["kokoro","Kokoro","English · Recommended"],["kitten","Kitten","English · Compact"],["piper","Piper","Spanish · Mexico"]] as const;
  if (!status.whisper || choices.some(([id])=>!status[id]?.downloadBytes)) return;
  let packs:Packs=status;
  const box=document.createElement("dialog");
  box.id="voice-welcome";
  box.setAttribute("aria-labelledby","setup-title");
  box.innerHTML=`<div class="setup-body"><h2 id="setup-title">Choose a local voice</h2>
    <p>VectoCode automatically finds your signed-in coding tools.</p>
    <div class="setup-clis">${state.providers.map(p=>`<span>${esc(p.name)} · ${p.authenticated?"Signed in":p.installed?"Sign-in needed":"Not installed"}</span>`).join("")}</div>
    <fieldset><legend>Read aloud</legend>${choices.map(([id,name,detail])=>`<label><input type="radio" name="speech-pack" value="${id}" ${id==="kokoro"?"checked":""}>
    <span>${name}<small>${detail}</small></span><small>${Math.ceil(packs[id].downloadBytes!/1e6)} MB</small></label>`).join("")}</fieldset>
    <p>Change speaker and speed in Settings → Voice.</p>
    <details><summary>Licenses and system requirements</summary><p></p></details>
    <p role="status"></p></div>
    <footer><p id="setup-transfer" aria-live="polite"></p><button class="btn-sec">Set up later</button><button class="btn-cta">Agree and download</button></footer>`;
  document.body.append(box);
  const current = () => box.querySelector<HTMLInputElement>("input:checked")!.value as Name;
  const required = () => [current(),"whisper" as const].filter(name=>!packs[name].ready);
  const [later,install] = box.querySelectorAll("button");
  const result=box.querySelector<HTMLElement>("[role=status]")!;
  function describe() {
    const bytes=required().reduce((sum,id)=>sum+(packs[id].installed?0:packs[id].downloadBytes??0),0);
    box.querySelector("#setup-transfer")!.textContent=(bytes?"With Whisper dictation · up to "+transferSize(bytes):"Voice and dictation already installed.");
    box.querySelector("details p")!.textContent=[packs[current()].license,packs.whisper.license,packs.whisper.requires].join(" ");
    install.textContent=bytes?"Agree and download":"Use installed voice";
  }
  describe();
  box.addEventListener("change",describe);
  const dismiss=()=>{box.close();box.remove();};
  box.addEventListener("cancel",e=>{e.preventDefault(); if(!install.disabled) dismiss();});
  later.onclick=()=>{dismiss(); void saveVoiceConfig({});};
  install.onclick=async ()=>{
    if (install.disabled || !canSetupVoice()) return;
    const engine=current();
    const fields=box.querySelector("fieldset")!;
    fields.disabled=later.disabled=install.disabled=true;
    try {
      for (const pack of required()) {
        result.textContent="Setting up "+pack+"…";
        packs=await post<Packs>("/api/voice/packs",{pack,action:packs[pack].installed?"verify":"install"});
        if (!packs[pack]?.ready) throw new Error("Check this pack in Settings → Voice.");
      }
      if (!await saveVoiceConfig({provider:"local_whisper_piper",localVoiceSource:"built_in",localTtsEngine:engine})) throw new Error("Could not save this voice.");
      dismiss();
      await refreshVoice();
      toast("Local speech is ready.");
    } catch(e) {
      fields.disabled=later.disabled=install.disabled=false;
      describe();
      result.textContent=(e as Error).message;
    }
  };
  box.showModal();
}
