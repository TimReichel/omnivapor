#!/bin/sh
# Builds the Windows version and stores it as an update package: test/package.sh <target folder> "<what is new?>"
set -eu
cd "$(dirname "$0")/.."
cargo build --release --target x86_64-pc-windows-gnu
mkdir -p "$1"
cp "${CARGO_TARGET_DIR:-target}"/x86_64-pc-windows-gnu/release/omnivapor.exe "$1/omnivapor.exe"
python3 - "$1" "$2" <<'PY'
import hashlib, json, re, sys
to, notes = sys.argv[1:]
version = re.search(r'^version = "(.+)"', open("Cargo.toml").read(), re.M)[1]
data = open(f"{to}/omnivapor.exe", "rb").read()
json.dump({"version": version, "sha256": hashlib.sha256(data).hexdigest(), "notes": notes}, open(f"{to}/update.json", "w"), ensure_ascii=False)
PY
