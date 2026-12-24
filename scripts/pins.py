#!/usr/bin/env python3
"""Versiones fijadas de las herramientas (pins.json) frente a las de GitHub.

  pins.py                                        tabla fijada / última
  pins.py --bump <herramienta> [--version TAG]   descarga, verifica y actualiza pins.json

FFmpeg: se toma el último autobuild de FIN DE MES (BtbN los conserva más tiempo).
"""
import argparse
import datetime as dt
import hashlib
import json
import re
import subprocess
import sys
import urllib.request
from pathlib import Path

PINS = Path(__file__).with_name("pins.json")


def gh(path):
    r = subprocess.run(["gh", "api", path], capture_output=True, text=True, encoding="utf-8")
    if r.returncode:
        sys.exit(f"gh api {path}: {r.stderr.strip()}")
    return json.loads(r.stdout)


def codeberg(path):
    return json.loads(download(f"https://codeberg.org/api/v1/{path}"))


def find_asset(pin, release):
    return next((a for a in release["assets"] if re.fullmatch(pin["asset"], a["name"])), None)


def month_end(tag):
    m = re.match(r"autobuild-(\d{4}-\d\d-\d\d)", tag)
    return bool(m) and (dt.date.fromisoformat(m[1]) + dt.timedelta(1)).day == 1


def release_for(pin, version=None):
    repo = pin["repo"]
    if repo.startswith("codeberg:"):
        return codeberg(f"repos/{repo.split(':', 1)[1]}/releases/" + (f"tags/{version}" if version else "latest"))
    if version:
        return gh(f"repos/{repo}/releases/tags/{version}")
    if repo != "BtbN/FFmpeg-Builds":
        return gh(f"repos/{repo}/releases/latest")
    for rel in gh(f"repos/{repo}/releases?per_page=100"):  # vienen de nueva a vieja
        if month_end(rel["tag_name"]) and find_asset(pin, rel):
            return rel
    sys.exit("No hay autobuild de fin de mes con el archivo de FFmpeg")


def download(url):
    req = urllib.request.Request(url, headers={"User-Agent": "pins.py"})
    with urllib.request.urlopen(req, timeout=300) as r:
        return r.read()


def upstream_hash(release, name):
    """Hash publicado en el archivo de sumas del proyecto, si lo hay."""
    sums = {"SHA2-256SUMS", "SHA256SUMS", "checksums.sha256", f"{name}.sha256sum"}
    for a in release["assets"]:
        if a["name"] not in sums:
            continue
        text = download(a["browser_download_url"]).decode("utf-8-sig", "replace")
        if a["name"] == f"{name}.sha256sum":  # Deno: salida de Get-FileHash
            m = re.search(r"\b[0-9a-fA-F]{64}\b", text)
            if m:
                return m[0].lower()
        for line in text.splitlines():
            parts = line.split(maxsplit=1)
            if len(parts) == 2 and parts[1].strip().lstrip("*") == name:
                return parts[0].lower()
        sys.exit(f"{a['name']} no trae el hash de {name}")
    return None


def bump(pins, tool, version):
    pin = pins[tool]
    rel = release_for(pin, version)
    asset = find_asset(pin, rel)
    if not asset:
        sys.exit(f"{rel['tag_name']} no tiene un archivo que cumpla {pin['asset']}")
    print(f"Descargando {asset['browser_download_url']}")
    sha = hashlib.sha256(download(asset["browser_download_url"])).hexdigest()
    checks = {
        "archivo de sumas": upstream_hash(rel, asset["name"]),
        "digest de GitHub": (asset.get("digest") or "").removeprefix("sha256:") or None,
    }
    for source, expected in checks.items():
        if expected and expected != sha:
            sys.exit(f"SHA-256 no coincide con el {source}: {expected} != {sha}")
        print(f"  {source}: {'coincide' if expected else 'no publicado'}")
    if not any(checks.values()):
        print("  AVISO: sin hash del proyecto con el que comparar")
    pin.update(version=rel["tag_name"], url=asset["browser_download_url"], sha256=sha)
    PINS.write_text(json.dumps(pins, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"{tool} -> {rel['tag_name']}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bump", metavar="HERRAMIENTA")
    ap.add_argument("--version", help="tag concreto para --bump")
    args = ap.parse_args()
    pins = json.loads(PINS.read_text(encoding="utf-8-sig"))
    if args.bump:
        if args.bump not in pins:
            ap.error(f"herramienta desconocida; hay: {', '.join(pins)}")
        return bump(pins, args.bump, args.version)
    print(f"{'herramienta':<13}{'fijada':<28}{'última':<28}estado")
    for name, pin in pins.items():
        latest = release_for(pin)["tag_name"]
        state = "al día" if latest == pin["version"] else "DISTINTA"
        print(f"{name:<13}{pin['version']:<28}{latest:<28}{state}")


if __name__ == "__main__":
    sys.stdout.reconfigure(errors="replace")
    main()
