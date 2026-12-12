import workerUrl from "./draft-worker.ts?worker&url";

// Browser history holds only a random tab identifier. Never write a prompt,
// quote, or file path to storage or send unsent text to the engine.
export function draftReload<T>(snapshot: () => T | null): Promise<T | null> {
  try {
    const nav = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined;
    const previous = nav?.type === "reload" && history.state?.draftTab;
    const name = previous || crypto.randomUUID();
    history.replaceState({ ...history.state, draftTab: name }, "");
    const worker = new SharedWorker(workerUrl, { name, type: "module", extendedLifetime: true } as WorkerOptions);
    window.addEventListener("pagehide", (event) => {
      if (!event.persisted) worker.port.postMessage(snapshot());
    });
    if (!previous) return Promise.resolve(null);
    return new Promise((resolve) => {
      const timeout = setTimeout(() => resolve(null), 1000);
      worker.port.onmessage = ({ data }) => { clearTimeout(timeout); resolve(data); };
      worker.onerror = () => { clearTimeout(timeout); resolve(null); };
      worker.port.postMessage("take");
    });
  } catch {
    // Embedded browsers without shared workers still preserve drafts on navigation.
    return Promise.resolve(null);
  }
}
