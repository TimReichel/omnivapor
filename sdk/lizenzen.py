"""Sammelt die Lizenztexte aller Pakete, die in omnivapor.exe stecken: python3 sdk/lizenzen.py [--pruefen]"""
import json, pathlib, re, subprocess, sys

ZIEL = pathlib.Path(__file__).parent.parent / "data" / "lizenzen.txt"
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", "x86_64-pc-windows-gnu"], cwd=ZIEL.parent.parent))
pakete = {p["id"]: p for p in meta["packages"]}
knoten = {n["id"]: n for n in meta["resolve"]["nodes"]}

# Nur was ins Programm gelangt. Quelltexte wie LuaJIT kommen dagegen als Bauhilfe herein, sind aber enthalten.
wurzel = meta["resolve"]["root"]
offen, dabei = [wurzel], set()
while offen:
    k = offen.pop()
    if k in dabei:
        continue
    dabei.add(k)
    for d in knoten[k]["deps"]:
        name = pakete[d["pkg"]]["name"]
        if any(x["kind"] is None for x in d["dep_kinds"]) or name.endswith("-src"):
            offen.append(d["pkg"])
dabei.discard(wurzel)

MUSTER = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense|ofl|ufl)", re.I)
texte, ohne = {}, []
for k in sorted(dabei, key=lambda k: (pakete[k]["name"], pakete[k]["version"])):
    p = pakete[k]
    ordner = pathlib.Path(p["manifest_path"]).parent
    dateien = sorted(f for f in ordner.rglob("*") if f.is_file() and MUSTER.search(f.name) and f.suffix.lower() in ("", ".txt", ".md") or f.parent.name == "LICENSES" and f.is_file())
    kopf = f"{p['name']} {p['version']} ({p['license'] or 'siehe Text'})"
    if not dateien:
        ohne.append(f"{kopf}, {p['repository'] or p['homepage'] or ''}")
    for f in dateien:
        t = f.read_text("utf-8", "replace").replace("\r\n", "\n").strip()
        if t:
            namen = texte.setdefault(t, [])
            if kopf not in namen:
                namen.append(kopf)

aus = ["Omnivapor enthält die folgenden Pakete anderer. Hier stehen ihre Lizenzen.\n"]
for datei, name in (("LICENSE-Millennium.md", "Millennium, data/classmap.json (MIT)"), ("LICENSE-SDK-LGPL.txt", "@steambrew/sdk 1.1.2, data/sdk.js, geändert (LGPL-2.1-only). Der Quelltext liegt jeder Veröffentlichung von Omnivapor als sdk-quelle.tar.gz bei")):
    texte[(ZIEL.parent.parent / datei).read_text("utf-8").strip()] = [name]
for t, namen in texte.items():
    aus.append("=" * 80 + "\n" + "\n".join(namen) + "\n" + "=" * 80 + "\n\n" + t + "\n")
if ohne:
    aus.append("=" * 80 + "\nOhne eigene Lizenzdatei im Paket. Wo Apache-2.0 zur Wahl steht, gilt sie, der Text steht oben. mlua-sys gehört zu mlua:\n" + "\n".join(ohne) + "\n")
neu = "\n".join(aus)
if "--pruefen" in sys.argv:
    sys.exit(0 if ZIEL.read_text("utf-8") == neu else "data/lizenzen.txt ist veraltet, bitte sdk/lizenzen.py ausführen")
ZIEL.write_text(neu, "utf-8")
print(len(dabei), "Pakete,", len(texte), "Texte,", len(neu), "Zeichen; ohne Datei:", *ohne, sep="\n")
