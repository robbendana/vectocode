export type ActFn = (el: HTMLElement, ev: Event) => void | Promise<void>;
// Every clickable control carries data-act="name"; modules register handlers here.
export const acts: Record<string, ActFn> = {};

export function installDispatcher(root: HTMLElement): void {
  root.addEventListener("click", (ev) => {
    const target = (ev.target as HTMLElement).closest<HTMLElement>("[data-act]");
    if (!target || target.hasAttribute("disabled")) return;
    const fn = acts[target.dataset.act!];
    if (fn) { void fn(target, ev); }
  });
}
