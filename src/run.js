((hash, modules, entries) => {
  const w = window;
  if (w.__sidecarJs) return;
  w.__sidecarJs = hash;
  const errors = (w.__sidecarErrors = []);
  const cache = [];
  const load = (id) => {
    if (!cache[id]) {
      const exports = {};
      cache[id] = { exports, done: null };
      cache[id].done = modules[id](exports, load);
    }
    return cache[id].done.then(() => cache[id].exports);
  };
  (async () => {
    // The scripts expect React in the main context. Wait for it briefly, but not forever.
    let shared = null;
    try { shared = w.opener; void shared?.document; } catch { shared = null; }
    for (let i = 0; shared && !shared.__sidecar && i < 50; i++) await new Promise((r) => setTimeout(r, 200));
    for (const [id, name] of entries) {
      load(id).catch((e) => { errors.push(name + ": " + e); console.error("[Omnivapor]", name, e); });
    }
  })();
})
