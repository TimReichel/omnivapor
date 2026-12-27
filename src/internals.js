(async () => {
  // Liefert je Steam-Modul eine Funktion daraus. Über sie findet Omnivapor den Gültigkeitsbereich des Moduls
  // und damit auch Namen, die Steam nicht exportiert, die Plugins aber brauchen.
  const w = window;
  while (!(w.App?.BFinishedInitBeforeLogin?.() ?? w.App?.BFinishedInitStageOne?.())) await new Promise((r) => setTimeout(r, 50));
  const urls = new Set([...document.querySelectorAll('link[rel="modulepreload"], script[type="module"][src]')].map((e) => e.href || e.src));
  const names = (w.__sidecarModuleNames = []);
  const found = [];
  for (const url of urls) {
    if (new URL(url).origin !== location.origin) continue;
    const m = await import(url).catch(() => ({}));
    const f = Object.values(m).find((v) => typeof v === "function" && !/\{\s*\[native code\]\s*\}$/.test(Function.prototype.toString.call(v)));
    if (f) names.push(new URL(url).pathname.split("/").pop()), found.push(f);
  }
  return found;
})()
