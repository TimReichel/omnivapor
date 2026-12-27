// Opens a plugin's settings page in the Steam window. The frame is our own, so that it does not depend
// on how Steam happens to build its dialogs.
(async (id) => {
  const w = window, R = w.SP_REACT, panel = w.MILLENNIUM_SIDEBAR_NAVIGATION_PANELS?.[id];
  if (!panel || !R || !w.SP_REACTDOM) return "The plugin is not loaded.";
  const find = () => ["SP Desktop_uid0", "SP BPM_uid0"].map((n) => w.g_PopupManager?.GetExistingPopup?.(n)?.window).find((p) => p && !p.closed);
  if (!find()) {
    // Steam is currently only running in the notification area.
    w.SteamClient?.URL?.ExecuteSteamURL?.("steam://open/main");
    for (let i = 0; i < 80 && !find(); i++) await new Promise((r) => setTimeout(r, 100));
  }
  const main = find();
  if (!main) return "Please open the Steam window first.";
  main.__sidecarPanel?.();

  const h = R.createElement, doc = main.document, host = doc.createElement("div");
  const root = w.SP_REACTDOM.createRoot(host);
  const key = (e) => e.key === "Escape" && close();
  const close = () => {
    delete main.__sidecarPanel;
    main.removeEventListener("keydown", key);
    root.unmount();
    host.remove();
  };
  main.__sidecarPanel = close;
  main.addEventListener("keydown", key);
  // An error in the plugin must not take Steam's interface down with it.
  class Guard extends R.Component {
    state = {};
    static getDerivedStateFromError(e) {
      return { e };
    }
    render() {
      const e = this.state.e;
      return e ? $BROKEN + " " + (e.message ?? e) : this.props.children;
    }
  }
  // Below Steam's own dialogs (1500), because the settings can open some themselves.
  const shade = { position: "fixed", inset: 0, zIndex: 1400, background: "#000a", display: "flex", alignItems: "center", justifyContent: "center", WebkitAppRegion: "no-drag" };
  const box = { width: "min(760px, 90vw)", maxHeight: "85vh", display: "flex", flexDirection: "column", background: "#171a21", color: "#dcdedf", borderRadius: 8, boxShadow: "0 12px 48px #000c" };
  const head = { display: "flex", justifyContent: "space-between", alignItems: "center", padding: "16px 20px", fontSize: 20, color: "#fff" };
  const cross = { all: "unset", cursor: "pointer", padding: "4px 10px", fontSize: 16 };
  root.render(
    h("div", { style: shade, onMouseDown: (e) => e.target === e.currentTarget && close() },
      h("div", { style: box, role: "dialog", className: "OmnivaporPluginSettings" },
        h("div", { style: head }, h("span", null, panel.title ?? id), h("button", { style: cross, onClick: close, "aria-label": $CLOSE }, "✕")),
        h("div", { style: { padding: "0 20px 20px", overflow: "auto" } }, h(Guard, null, h(R.Suspense, { fallback: null }, panel.content))))));
  doc.body.append(host);
  main.SteamClient?.Window?.BringToFront?.();
  return "open";
})($NAME)
