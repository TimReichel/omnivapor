(async () => {
  // Stellt React für Theme-Skripte bereit, so wie es Millennium-Themes erwarten.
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
        // Verpackte CommonJS-Module wie React selbst.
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
    // Findet Millenniums Schnittstelle React schon vor, sucht sie dies nicht mehr selbst.
    const jsx = find((m) => m.jsx && Object.keys(m).length === 1)?.jsx;
    w.SP_JSX_FACTORY ??= jsx && w.SP_REACT ? { Fragment: w.SP_REACT.Fragment, jsx, jsxs: jsx } : find((m) => m.jsx && m.jsxs && m.Fragment);
  }
  w.MILLENNIUM_API ??= { openQuickAccess() {} };
  const state = "bereit:" + (w.SP_REACT ? "react" : "-") + (w.SP_REACTDOM ? "+dom" : "");
  // Kurz nach dem Start fehlen manche Module noch, dann wird es später erneut versucht.
  if (w.SP_REACT && w.SP_REACTDOM) w.__sidecar = state;
  return state;
})()
