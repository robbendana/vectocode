// A single tab's handoff during a reload. Keep the draft in RAM only, consume it
// once, and forget it even if the user closed the page instead of reloading.
let snapshot: unknown;
let expires = 0;
self.addEventListener("connect", (event) => {
  const [port] = (event as MessageEvent).ports;
  port.onmessage = ({ data }) => {
    if (data === "take") {
      port.postMessage(Date.now() < expires ? snapshot : null);
      snapshot = null;
    } else {
      snapshot = data;
      expires = Date.now() + 10_000;
      setTimeout(() => { if (Date.now() >= expires) snapshot = null; }, 10_000);
    }
  };
});
