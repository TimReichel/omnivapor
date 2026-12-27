// Bereitet eine Shop- oder Community-Seite für Plugins vor. Läuft wie bei einer Browser-Erweiterung in einem
// abgetrennten Bereich: Plugins sehen und ändern die Seite, die Skripte der Seite kommen aber nicht an die Plugins heran.
(() => {
  const w = window, at = location;
  // Dieselbe Regel wie theme::is_web.
  const allowed = ["https://store.steampowered.com", "https://steamcommunity.com"].includes(at.origin) && !at.href.includes("/login") && !at.href.includes("/checkout");
  if (w.top !== w || !allowed || w.__sidecarWeb) return;
  const until = async (ok) => {
    for (let i = 0; i < 300 && !ok(); i++) await new Promise((r) => setTimeout(r, 20));
    if (!ok()) throw new Error("Millenniums Schnittstelle startet nicht.");
  };
  const loadSdk = () => {
    $SDK
  };
  const say = (name, e) => {
    console.error("[Omnivapor]", name, e);
    w.$BINDING?.(JSON.stringify({ sidecar: "fehler", name, text: String(e?.message ?? e) }));
  };
  const ready = (async () => {
    await until(() => w.$BINDING);
    loadSdk();
    await until(() => w.__sidecarSdk);
    await new w.__sidecarSdk().startBrowser([], [], []);
  })();
  ready.catch(() => {});
  // Werte der Seite wie g_rgProfileData, die ein Plugin lesen will. Es kommen nur Daten herüber, keine Funktionen.
  const mirror = (names) => {
    for (const name of names) {
      if (name in w) continue;
      Object.defineProperty(w, name, {
        configurable: true,
        set: (value) => Object.defineProperty(w, name, { value, writable: true, configurable: true }),
        get: () => {
          let v;
          const on = (e) => (v = e.detail);
          w.addEventListener("sidecar-wert", on);
          w.dispatchEvent(new CustomEvent("sidecar-lesen", { detail: name }));
          w.removeEventListener("sidecar-wert", on);
          return typeof v === "string" && v ? JSON.parse(v) : undefined;
        },
      });
    }
  };
  const done = new Set();
  w.__sidecarWeb = {
    run(key, name, pattern, names, code) {
      if (done.has(key)) return;
      done.add(key);
      ready
        .then(() => {
          if (pattern && !new RegExp(pattern).test(at.href)) return;
          mirror(names);
          const root = document.documentElement;
          const list = (root.getAttribute("data-millennium-plugin") ?? "").split(" ").filter(Boolean);
          if (!list.includes(name)) root.setAttribute("data-millennium-plugin", [...list, name].join(" "));
          return code();
        })
        .catch((e) => say(name, e));
    },
    css(text) {
      const s = new CSSStyleSheet();
      s.replaceSync(text);
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, s];
    },
  };
  w.addEventListener("unhandledrejection", (e) => say("auf der Webseite", e.reason));
})()
