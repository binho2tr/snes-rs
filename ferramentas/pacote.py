"""Monta o pacote de download: os programas, o LEIA-ME e as licenças.

Uso, depois de `cargo build --release`: python pacote.py <nome>
"""

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parent.parent
name = sys.argv[1]
folder = root / "target" / "pacotes" / name
folder.mkdir(parents=True, exist_ok=True)

suffix = ".exe" if os.name == "nt" else ""
for program in ["snes-rs", "snes-cli"]:
    shutil.copy2(root / "target" / "release" / (program + suffix), folder)
shutil.copy2(root / "README.pt-BR.md", folder / "LEIA-ME.md")
shutil.copy2(root / "README.md", folder)
shutil.copy2(root / "LICENSE", folder)
licenses = folder / "licencas"
shutil.copytree(root / "licencas", licenses, dirs_exist_ok=True)
shutil.copy2(root / "crates/snes-desktop/assets/OFL.txt", licenses / "fonte-figtree.txt")

# As bibliotecas usadas pedem que os avisos delas acompanhem o programa.
target = subprocess.run(["rustc", "-vV"], check=True, capture_output=True, text=True).stdout
target = target.split("host: ")[1].split()[0]
data = subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
    cwd=root, check=True, capture_output=True, encoding="utf-8",
).stdout
with open(licenses / "bibliotecas.txt", "w", encoding="utf-8") as out:
    for package in sorted(json.loads(data)["packages"], key=lambda p: (p["name"], p["version"])):
        if package["source"] is None:
            continue
        out.write(f"{'=' * 78}\n{package['name']} {package['version']}: {package['license']}\n")
        out.write(f"{package['repository'] or ''}\n\n")
        here = Path(package["manifest_path"]).parent
        for file in sorted(here.iterdir()):
            if file.is_file() and file.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")):
                out.write(file.read_text(encoding="utf-8", errors="replace").strip() + "\n\n")

shutil.make_archive(str(folder), "zip" if os.name == "nt" else "gztar", folder.parent, name)
shutil.rmtree(folder)
print("\n".join(path.name for path in folder.parent.iterdir()))
