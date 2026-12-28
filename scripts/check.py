#!/usr/bin/env python3
"""Todas las comprobaciones con un comando: una línea por cada una y detalle
solo de las que fallan.

  check.py             todo
  check.py --no-cargo  solo lo rápido (dependencias de DLL y JavaScript)
"""
import shutil
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(name, cmd, cwd=ROOT):
    start = time.monotonic()
    try:
        r = subprocess.run(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           text=True, encoding="utf-8", errors="replace")
        ok, out = r.returncode == 0, r.stdout
    except OSError as e:
        ok, out = False, str(e)
    return name, "OK" if ok else "FALLA", f"{time.monotonic() - start:.1f} s", out


def cargo_checks():
    """En serie, para no saturar el PC: motor, Suite y Rueda."""
    results = []
    for name in ("core", "src-tauri", "rueda"):
        folder = ROOT / name
        results.append(run(f"cargo test {name}", ["cargo", "test"], folder))
        results.append(run(f"cargo clippy {name}", ["cargo", "clippy", "--all-targets", "--", "-D", "warnings"], folder))
        if shutil.which("cargo-audit"):
            results.append(run(f"cargo audit {name}", ["cargo", "audit"], folder))
        else:
            results.append((f"cargo audit {name}", "--", "no instalado", ""))
    return results


def main():
    # La app montada si existe; si no, las herramientas descargadas.
    deps = next((p for p in (ROOT / "dist" / "app", ROOT / "vendor" / "bin") if p.is_dir()), None)
    with ThreadPoolExecutor() as pool:
        cargo = None if "--no-cargo" in sys.argv else pool.submit(cargo_checks)
        others = []
        if deps:
            others.append(pool.submit(run, f"check-deps {deps.relative_to(ROOT)}", [
                "powershell", "-NoProfile", "-ExecutionPolicy", "Bypass",
                "-File", str(ROOT / "scripts" / "check-deps.ps1"), "-Paths", str(deps)]))
        others += [pool.submit(run, f"node --check {js.name}", ["node", "--check", str(js)])
                   for js in sorted((ROOT / "ui").rglob("*.js"))]
        results = (cargo.result() if cargo else []) + [f.result() for f in others]
    if not deps:
        results.append(("check-deps", "FALLA", "no hay dist\\app ni vendor\\bin", ""))

    for name, state, info, _ in results:
        print(f"{state:<6}{name}  ({info})")
    failed = [r for r in results if r[1] == "FALLA"]
    for name, _, _, out in failed:
        print(f"\n===== {name} =====\n{out.strip()}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    sys.stdout.reconfigure(errors="replace")
    main()
