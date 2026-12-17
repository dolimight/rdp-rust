"""Rebuild or check the notices for the locked Windows application graph."""
import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LICENSE = ROOT / "LICENSE"
OUTPUT = ROOT / "THIRD_PARTY_NOTICES.md"
KNOWN = {"MIT", "Apache-2.0", "Unicode-3.0", "ISC", "BSD-2-Clause", "BSD-3-Clause",
         "0BSD", "Zlib", "Unlicense", "CC0-1.0", "MIT-0", "BSL-1.0", "LLVM-exception"}
EXTRA = {"rust-i18n-support": "rust-i18n-MIT.txt", "taffy": "taffy-MIT.txt",
         "seahash": "seahash-MIT.txt"}
NESTED = {"aws-lc-sys", "libopus_sys", "libz-sys", "ring", "regex-syntax", "tracing-core"}


def packages():
    raw = subprocess.check_output(["cargo", "metadata", "--locked", "--format-version=1",
                                   "--filter-platform", "x86_64-pc-windows-gnullvm"], cwd=ROOT)
    graph = json.loads(raw)
    pkgs = {p["id"]: p for p in graph["packages"]}
    nodes = {n["id"]: n for n in graph["resolve"]["nodes"]}
    pending = [next(i for i, p in pkgs.items() if p["name"] == "rdp-rust")]
    seen = set()
    while pending:
        key = pending.pop()
        p = pkgs[key]
        if key in seen or any("proc-macro" in t["kind"] for t in p["targets"]):
            continue
        seen.add(key)
        for dep in nodes[key]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                pending.append(dep["pkg"])
        if p["name"] not in {"rdp-rust", "rdp-rust-core"}:
            yield p


def notices(p):
    folder = Path(p["manifest_path"]).parent
    name = p["name"]
    spdx = p["license"] or ""
    tokens = set(re.findall(r"[\w.-]+", spdx)) - {"OR", "AND", "WITH"}
    if not tokens or tokens - KNOWN:
        raise ValueError(f"Review license for {name}: {spdx}")
    paths = folder.rglob("*") if name in NESTED else folder.iterdir()
    files = [f for f in paths if f.is_file() and
             re.match(r"^(licen[cs]e|copying|copyright|notice|unlicense)([.-]|$)", f.name, re.I)]
    if name in EXTRA:
        files.append(ROOT / "licenses" / EXTRA[name])
    if name.startswith("ironrdp-"):
        files.append(ROOT / "licenses/IronRDP-MIT.txt")
    if "Apache-2.0" in tokens:
        files.append(LICENSE)
    if not files:
        raise ValueError(f"Missing notices for {name}")
    for f in files:
        yield f.read_text(encoding="utf-8-sig").strip()


def render():
    texts, rows = {}, []
    for p in sorted(packages(), key=lambda p: (p["name"], p["version"])):
        ids = set()
        for text in notices(p):
            if not text:
                raise ValueError("Empty notice for " + p["name"])
            digest = hashlib.sha256(text.encode()).hexdigest()[:12]
            texts[digest] = text
            ids.add(digest)
        links = ", ".join(f"[{i}](#notice-{i})" for i in sorted(ids))
        rows.append(f"| {p['name']} | {p['version']} | {p['license']} | {links} |")
    lines = ["# Third-party notices", "",
             "RDP Rust uses IronRDP by Devolutions Inc., Teleport and contributors, "
             "GPUI, GPUI Kit, Lucide icons, Opus and the components listed below. "
             "Upstream terms apply to their respective components. The two vendored "
             "IronRDP crates include local changes described in vendor/README.md.", "",
             "Generated from Cargo.lock for Windows x64. Identical texts are shared. "
             "For dual-licensed packages shipped with only Apache terms, RDP Rust uses Apache 2.0. "
             "The installer also includes Rust library attribution in COPYRIGHT-library.html.", "",
             "| Package | Version | Declared terms | Texts |", "|---|---|---|---|", *rows]
    for key, text in sorted(texts.items()):
        lines.extend(["", f"## Notice {key}", "", "~~~~text", text, "~~~~"])
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    result = render()
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf8") != result:
            raise SystemExit("Notices are stale. Run mise exec -- python scripts/notices.py")
    else:
        OUTPUT.write_text(result, encoding="utf8", newline="\n")
