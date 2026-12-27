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
    // Wie in einem Modul: strikt und mit eigenen Namen.
    await (async () => {
"use strict";
/*$CODE*/
    })();
    for (let i = 0; i < 50 && !loaded(); i++) await new Promise((r) => setTimeout(r, 100));
    // Fehler im Startcode zeigen sich erst danach.
    await new Promise((r) => setTimeout(r, 500));
    if (!loaded()) throw last ?? "hat sich nicht angemeldet";
  };
  load().then(() => say("geladen"), (e) => say("fehler", e?.message ?? e)).finally(() => w.removeEventListener("unhandledrejection", miss));
})()
