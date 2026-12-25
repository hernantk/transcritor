"""Junta em um arquivo as licencas das bibliotecas Rust usadas pelo programa.

Uso: python licencas.py PASTA_DO_APP ARQUIVO_DE_SAIDA
"""
import json, os, subprocess, sys

app, saida = sys.argv[1:3]
meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"],
    cwd=app, check=True, capture_output=True).stdout)
usados = {n["id"] for n in meta["resolve"]["nodes"]}
partes, textos = [], {}
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["id"] not in usados or p["name"] == "transcritor":
        continue
    pasta = os.path.dirname(p["manifest_path"])
    arquivos = [f for f in sorted(os.listdir(pasta))
                if f.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")) and os.path.isfile(os.path.join(pasta, f))]
    linha = f"{p['name']} {p['version']} - {p.get('license') or 'ver arquivo'} - {p.get('repository') or ''}"
    partes.append(linha)
    for f in arquivos:
        t = open(os.path.join(pasta, f), encoding="utf8", errors="replace").read().strip()
        textos.setdefault(t, []).append(p["name"])
with open(saida, "w", encoding="utf8") as s:
    s.write("Bibliotecas Rust usadas pelo Transcritor\n\n" + "\n".join(partes) + "\n")
    for t, nomes in textos.items():
        s.write("\n" + "=" * 100 + "\n" + ", ".join(sorted(set(nomes))) + "\n" + "=" * 100 + "\n\n" + t + "\n")
print(len(partes), "bibliotecas,", len(textos), "textos")
