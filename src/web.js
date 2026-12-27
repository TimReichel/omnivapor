// Prepares a store or community page for plugins. Runs in an isolated world like a browser extension:
// plugins see and change the page, but the scripts of the page cannot reach the plugins.
(() => {
  const w = window, at = location;
  // The same rule as theme::is_web.
  const allowed = ["https://store.steampowered.com", "https://steamcommunity.com"].includes(at.origin) && !at.href.includes("/login") && !at.href.includes("/checkout");
  if (w.top !== w || !allowed || w.__sidecarWeb) return;
  const until = async (ok) => {
    for (let i = 0; i < 300 && !ok(); i++) await new Promise((r) => setTimeout(r, 20));
    if (!ok()) throw new Error("The plugin SDK does not start.");
  };
  const loadSdk = () => {
    $SDK
  };
  const say = (name, e) => {
    console.error("[Omnivapor]", name, e);
    w.$BINDING?.(JSON.stringify({ sidecar: "error", name, text: String(e?.message ?? e) }));
  };
  const ready = (async () => {
    await until(() => w.$BINDING);
    loadSdk();
    await until(() => w.__sidecarSdk);
    await new w.__sidecarSdk().startBrowser([], [], []);
  })();
  ready.catch(() => {});
  // Values of the page such as g_rgProfileData that a plugin wants to read. Only data comes across, no functions.
  const mirror = (names) => {
    for (const name of names) {
      if (name in w) continue;
      Object.defineProperty(w, name, {
        configurable: true,
        set: (value) => Object.defineProperty(w, name, { value, writable: true, configurable: true }),
        get: () => {
          let v;
          const on = (e) => (v = e.detail);
          w.addEventListener("omnivapor-value", on);
          w.dispatchEvent(new CustomEvent("omnivapor-read", { detail: name }));
          w.removeEventListener("omnivapor-value", on);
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
  w.addEventListener("unhandledrejection", (e) => say("on the web page", e.reason));
})()
