(async () => {
  // Provides React for theme scripts, the way themes expect it.
  const w = window;
  if (w.__sidecar) return w.__sidecar;
  if (!w.SP_REACT || !w.SP_REACTDOM) {
    const urls = new Set();
    document.querySelectorAll('link[rel="modulepreload"]').forEach((l) => urls.add(l.href));
    document.querySelectorAll('script[type="module"][src]').forEach((s) => urls.add(s.src));
    const found = [];
    for (const u of urls) {
      let ns;
      try { ns = await import(u); } catch { continue; }
      for (const k of Object.keys(ns)) {
        const v = ns[k];
        found.push(v);
        // Wrapped CommonJS modules such as React itself.
        if (typeof v === "function" && v.length === 0) {
          const src = Function.prototype.toString.call(v);
          if (src.length < 200 && /exports\s*:\s*\{\s*\}/.test(src)) try { found.push(v()); } catch {}
        }
      }
    }
    const find = (f) => found.find((m) => { try { return m && f(m); } catch { return false; } });
    w.SP_REACT ??= find((m) => m.Component && m.PureComponent && m.useLayoutEffect);
    const dom = find((m) => m.createPortal && m.createRoot);
    const parts = { ...find((m) => m.createPortal && m.flushSync), ...find((m) => m.createRoot) };
    w.SP_REACTDOM ??= dom ?? (parts.createPortal ? parts : undefined);
    // If the SDK already finds React, it does not look for it itself.
    const jsx = find((m) => m.jsx && Object.keys(m).length === 1)?.jsx;
    w.SP_JSX_FACTORY ??= jsx && w.SP_REACT ? { Fragment: w.SP_REACT.Fragment, jsx, jsxs: jsx } : find((m) => m.jsx && m.jsxs && m.Fragment);
  }
  w.MILLENNIUM_API ??= { openQuickAccess() {} };
  const state = "ready:" + (w.SP_REACT ? "react" : "-") + (w.SP_REACTDOM ? "+dom" : "");
  // Shortly after the start some modules are still missing. Then it is tried again later.
  if (w.SP_REACT && w.SP_REACTDOM) w.__sidecar = state;
  return state;
})()
