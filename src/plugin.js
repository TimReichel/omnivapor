(() => {
  const name = $NAME, mark = $MARK, w = window;
  (w.__sidecarPlugins ??= []).push(mark);
  const say = (kind, text) => w.__private_millennium_ffi_do_not_use__(JSON.stringify({ sidecar: kind, name, text: String(text ?? "") }));
  let last;
  const miss = (e) => (last = e.reason);
  const loaded = () => w.PLUGIN_LIST?.[name]?.__millennium_internal_plugin_name_do_not_use_or_change__;
  const load = async () => {
    await w.__sidecarReady;
    w.addEventListener("unhandledrejection", miss);
    // What plugins written for Omnivapor use. The names behind it come from the SDK.
    const omnivapor = {
      name,
      api: w.MILLENNIUM_API,
      /** Reports the plugin as loaded. `settings` is an optional page: { title, content }. */
      register(exports = {}, settings) {
        const own = ((w.PLUGIN_LIST ??= {})[name] ??= {});
        Object.assign(own, exports, { __millennium_internal_plugin_name_do_not_use_or_change__: name });
        if (settings) (w.MILLENNIUM_SIDEBAR_NAVIGATION_PANELS ??= {})[name] = settings;
        w.MILLENNIUM_BACKEND_IPC?.postMessage(1, { pluginName: name });
      },
      rerender: () => w.MILLENNIUM_STEAM_FORCE_RERENDER?.(),
    };
    // As in a module: strict and with names of its own.
    await (async () => {
"use strict";
/*$CODE*/
    })();
    for (let i = 0; i < 50 && !loaded(); i++) await new Promise((r) => setTimeout(r, 100));
    // Errors in the start code only show up afterwards.
    await new Promise((r) => setTimeout(r, 500));
    if (!loaded()) throw last ?? "did not register";
  };
  load().then(() => say("loaded"), (e) => say("error", e?.message ?? e)).finally(() => w.removeEventListener("unhandledrejection", miss));
})()
