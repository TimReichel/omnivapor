window.__sidecarReady ??= (async () => {
  // Wartet, bis Steam angemeldet ist und Omnivapor die internen Namen beigesteuert hat (internals.js),
  // und stellt dann Millenniums Schnittstelle für Plugins bereit.
  const w = window;
  const until = async (ok, limit) => {
    for (const end = Date.now() + limit; !ok() && Date.now() < end; ) await new Promise((r) => setTimeout(r, 50));
    return ok();
  };
  await until(() => w.App?.BFinishedInitBeforeLogin?.() ?? w.App?.BFinishedInitStageOne?.(), Infinity);
  await until(() => w.__sidecarInternalsDone, 15000);
  w.__sidecarLoadSdk();
  if (!(await until(() => w.__sidecarSdk, 15000))) throw new Error("Millenniums Schnittstelle startet nicht.");
  // Halb gefülltes aus setup.js würde die Schnittstelle für fertig halten.
  if (!w.SP_JSX_FACTORY) delete w.SP_REACT;
  await new w.__sidecarSdk().startClient($VERSION, []);
  delete w.__sidecarInternals;

  // Steams Code schreibt Zeichenketten inzwischen als `Text` statt "Text". Plugins, die nach der alten
  // Schreibweise suchen, finden nichts mehr. Eine erfolglose Suche läuft deshalb ein zweites Mal, und zwar
  // mit Quelltext in der alten Schreibweise. Steam selbst merkt davon nichts.
  const api = w.MILLENNIUM_API;
  const proto = Function.prototype;
  const original = proto.toString;
  const texts = new WeakMap();
  const quoted = function toString() {
    let t = texts.get(this);
    if (t === undefined) texts.set(this, (t = original.call(this).replace(/`([^`\\$"]*)`/g, '"$1"')));
    return t;
  };
  const empty = (r) => r === undefined || r === null || (Array.isArray(r) && !r.some((x) => x !== undefined));
  for (const name of ["findModule", "findModuleExport", "findModuleByExport", "findModuleDetailsByExport", "findModuleChild", "findAllModules"]) {
    const search = api[name];
    if (typeof search !== "function") continue;
    api[name] = (...args) => {
      const first = search(...args);
      if (!empty(first) || proto.toString !== original) return first;
      proto.toString = quoted;
      try {
        return search(...args);
      } finally {
        proto.toString = original;
      }
    };
  }
})(), undefined
