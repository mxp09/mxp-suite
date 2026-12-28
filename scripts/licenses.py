#!/usr/bin/env python3
"""Escribe los avisos de licencia de las librerías que acaban dentro de los .exe.

  licenses.py <archivo de salida>

Solo cuenta las dependencias normales de Windows: las de compilar o probar no se reparten.
"""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")


def shipped(project):
    out = subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"],
                         cwd=ROOT / project, stdout=subprocess.PIPE, check=True).stdout
    meta = json.loads(out)
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, pending = set(), [meta["resolve"]["root"]]
    while pending:
        node = pending.pop()
        if node not in seen:
            seen.add(node)
            pending += [d["pkg"] for d in nodes[node]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return [p for p in meta["packages"] if p["id"] in seen and p["source"]]


def main(dest):
    packages = {(p["name"], p["version"]): p for project in ("src-tauri", "rueda") for p in shipped(project)}
    texts, index = {}, []
    for (name, version), p in sorted(packages.items()):
        index.append(f"{name} {version}  |  {p['license'] or 'ver su web'}  |  {p['repository'] or 'https://crates.io/crates/' + name}")
        files = [f for f in sorted(Path(p["manifest_path"]).parent.iterdir()) if f.is_file() and f.name.upper().startswith(NAMES)]
        if not files:  # no trae el texto: quedan su licencia, su web y sus autores
            index[-1] += f"  |  autores: {', '.join(p['authors']) or 'los de su web'}"
        for f in files:
            text = "\n".join(line.rstrip() for line in f.read_text(encoding="utf-8", errors="replace").strip().splitlines())
            texts.setdefault(text, []).append(f"{name} {version}")
    parts = ["LIBRERÍAS QUE MXP SUITE Y MXP RUEDA LLEVAN DENTRO", "", *index]
    for text, users in texts.items():
        parts += ["", "=" * 78, ", ".join(dict.fromkeys(users)), "-" * 78, text]
    Path(dest).write_text("\n".join(parts) + "\n", encoding="utf-8-sig")
    print(f"{len(packages)} librerías, {len(texts)} textos de licencia")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
