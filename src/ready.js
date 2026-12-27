window.__sidecarReady ??= (async () => {
  // Waits until Steam is signed in and Omnivapor has contributed the internal names (internals.js),
  // then provides the SDK for plugins.
  const w = window;
  const until = async (ok, limit) => {
    for (const end = Date.now() + limit; !ok() && Date.now() < end; ) await new Promise((r) => setTimeout(r, 50));
    return ok();
  };
  await until(() => w.App?.BFinishedInitBeforeLogin?.() ?? w.App?.BFinishedInitStageOne?.(), Infinity);
  await until(() => w.__sidecarInternalsDone, 15000);
  w.__sidecarLoadSdk();
  if (!(await until(() => w.__sidecarSdk, 15000))) throw new Error("The plugin SDK does not start.");
  // The half-filled values from setup.js would make the SDK think it is done.
  if (!w.SP_JSX_FACTORY) delete w.SP_REACT;
  await new w.__sidecarSdk().startClient($VERSION, []);
  delete w.__sidecarInternals;

  // Steam's code now writes strings as `text` instead of "text". Plugins that search for the old
  // notation find nothing any more. So a search without a result runs a second time, on source text
  // in the old notation. Steam itself does not notice.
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
