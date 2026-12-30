"""Collects the license texts of all packages inside omnivapor.exe: python3 sdk/licenses.py [--check]"""
import json, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).parent.parent
TARGET = ROOT / "data" / "licenses.txt"
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", "x86_64-pc-windows-gnu"], cwd=ROOT))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# Only what ends up in the program. Sources such as LuaJIT come in as build dependencies but are included.
root = meta["resolve"]["root"]
todo, included = [root], set()
while todo:
    k = todo.pop()
    if k in included:
        continue
    included.add(k)
    for d in nodes[k]["deps"]:
        name = packages[d["pkg"]]["name"]
        if any(x["kind"] is None for x in d["dep_kinds"]) or name.endswith("-src"):
            todo.append(d["pkg"])
included.discard(root)

PATTERN = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense|ofl|ufl)", re.I)
texts, without = {}, []
for k in sorted(included, key=lambda k: (packages[k]["name"], packages[k]["version"])):
    p = packages[k]
    folder = pathlib.Path(p["manifest_path"]).parent
    files = sorted(f for f in folder.rglob("*") if f.is_file() and PATTERN.search(f.name) and f.suffix.lower() in ("", ".txt", ".md") or f.parent.name == "LICENSES" and f.is_file())
    head = f"{p['name']} {p['version']} ({p['license'] or 'see text'})"
    if not files:
        without.append(f"{head}, {p['repository'] or p['homepage'] or ''}")
    for f in files:
        t = f.read_text("utf-8", "replace").replace("\r\n", "\n").strip()
        if t:
            names = texts.setdefault(t, [])
            if head not in names:
                names.append(head)

out = ["Omnivapor contains the following packages by others. These are their licenses.\n"]
for file, name in (("data/fonts/LICENSE-Archivo.txt", "Archivo, data/fonts, cut down to Latin letters (OFL-1.1)"), ("LICENSE-classmap.md", "Millennium, data/classmap.json (MIT)"), ("LICENSE-SDK-LGPL.txt", "@steambrew/sdk 1.1.2, data/sdk.js, modified (LGPL-2.1-only). Its source comes with every release of Omnivapor as sdk-source.tar.gz")):
    texts[(ROOT / file).read_text("utf-8").strip()] = [name]
for t, names in texts.items():
    out.append("=" * 80 + "\n" + "\n".join(names) + "\n" + "=" * 80 + "\n\n" + t + "\n")
if without:
    out.append("=" * 80 + "\nWithout a license file of their own in the package. Where Apache-2.0 is an option it applies, its text is above. mlua-sys belongs to mlua:\n" + "\n".join(without) + "\n")
new = "\n".join(out)
if "--check" in sys.argv:
    sys.exit(0 if TARGET.read_text("utf-8") == new else "data/licenses.txt is outdated, please run sdk/licenses.py")
TARGET.write_text(new, "utf-8")
print(len(included), "packages,", len(texts), "texts,", len(new), "characters; without a file:", *without, sep="\n")
