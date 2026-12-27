((css, links, hash) => {
  const w = window, d = document;
  if (!d.body || w.__sidecar === hash || w.__sidecar === "blockiert:" + hash) return w.__sidecar || "";
  // Sichtbare Elemente zählen, um ein Theme zu erkennen, das die Seite leer macht.
  const visible = () => {
    let n = 0;
    for (const e of [...d.body.querySelectorAll("*")].slice(0, 3000)) {
      if (!e.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
      const r = e.getBoundingClientRect();
      if (r.width > 1 && r.height > 1) n++;
    }
    return n;
  };
  const old = w.__sidecarSheet;
  if (old) old.disabled = true;
  const before = visible(), href = location.href;
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(css);
  d.adoptedStyleSheets = [...d.adoptedStyleSheets.filter((s) => s !== old), sheet];
  w.__sidecarSheet = sheet;
  w.__sidecar = hash;
  d.querySelectorAll("link[data-sidecar]").forEach((l) => l.remove());
  for (const href of links) {
    const l = d.createElement("link");
    l.rel = "stylesheet";
    l.href = href;
    l.dataset.sidecar = "";
    d.head.appendChild(l);
  }
  setTimeout(() => {
    if (w.__sidecarSheet !== sheet || location.href !== href || before < 15) return;
    if (visible() >= before * 0.1) return;
    sheet.disabled = true;
    if (visible() >= before * 0.5) w.__sidecar = "blockiert:" + hash;
    else sheet.disabled = false;
  }, 2500);
  return hash;
})
