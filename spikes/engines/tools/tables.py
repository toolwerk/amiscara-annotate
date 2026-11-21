"""Erzeugt Markdown-Tabellen aus out/results/*.jsonl.

Aufruf: python3 -I tools/tables.py out/results
"""
import json
import os
import sys
from collections import defaultdict

RES = sys.argv[1]
ENG = ["pdfium", "mupdf", "hayro", "poppler", "pdfkit", "oxide"]
SHORT = {
    "iso32000.pdf": "Text (ISO 32000, 756 S.)",
    "scan_cu31924028972333.pdf": "Scan (536 S., JPX+JBIG2)",
    "usgs_sf_north.pdf": "Karte (USGS, 1 S.)",
}


def load(name):
    path = os.path.join(RES, name)
    if not os.path.exists(path):
        return []
    with open(path) as f:
        return [json.loads(l) for l in f if l.strip().startswith("{")]


def fmt(v, digits=1):
    if v is None:
        return "-"
    if v >= 100:
        return f"{v:.0f}"
    return f"{v:.{digits}f}"


def table(header, rows):
    out = ["| " + " | ".join(header) + " |", "|" + "|".join(["---"] * len(header)) + "|"]
    out += ["| " + " | ".join(str(c) for c in r) + " |" for r in rows]
    print("\n".join(out) + "\n")


b = [d for f in sorted(os.listdir(RES)) if f.startswith("bench_") for d in load(f)]
by = defaultdict(dict)
for d in b:
    by[(d["cmd"], d["file"], d.get("page"), d.get("scale"), d.get("threads"))][d["engine"]] = d

print("### Oeffnen (Median ms, 5 Laeufe, Datei im Cache)\n")
rows = []
for f in SHORT:
    k = ("open", f, None, None, None)
    rows.append([SHORT[f]] + [fmt(by[k].get(e, {}).get("median_ms")) for e in ENG])
table(["Datei"] + ENG, rows)

print("### Rendern einer Seite (Median ms; 1x = 72 dpi, 2x = 144 dpi, 3x = 216 dpi)\n")
rows = []
for f, p in [("iso32000.pdf", 0), ("iso32000.pdf", 747), ("scan_cu31924028972333.pdf", 10), ("usgs_sf_north.pdf", 0)]:
    for s in (1.0, 2.0, 3.0):
        k = ("render", f, p, s, None)
        if not by[k]:
            continue
        px = next(iter(by[k].values()))["px"]
        rows.append([f"{SHORT[f].split(' (')[0]} S.{p + 1} {int(s)}x ({px[0]}x{px[1]})"]
                    + [fmt(by[k].get(e, {}).get("median_ms")) for e in ENG])
table(["Seite"] + ENG, rows)

print("### Alle Seiten als Miniatur (200 px breit), Gesamtzeit in s\n")
rows = []
for f in ["iso32000.pdf", "scan_cu31924028972333.pdf"]:
    for t in (1, 8):
        k = ("thumbs", f, None, None, t)
        rows.append([f"{SHORT[f]}, {t} Thread(s)"]
                    + [fmt(by[k].get(e, {}).get("total_ms", None) and by[k][e]["total_ms"] / 1000, 2) for e in ENG])
table(["Lauf"] + ENG, rows)

print("### Text mit Positionen (alle Seiten) und Volltextsuche\n")
rows = []
for f in ["iso32000.pdf", "scan_cu31924028972333.pdf"]:
    k = ("text", f, None, None, None)
    rows.append([f"Text extrahieren {SHORT[f]}: ms gesamt"] + [fmt(by[k].get(e, {}).get("total_ms")) for e in ENG])
    rows.append([f"  Zeichen ohne Leerraum"] + [str(by[k].get(e, {}).get("nonspace_chars", "-")) for e in ENG])
for f, n in [("iso32000.pdf", "annotation"), ("scan_cu31924028972333.pdf", "philosophy")]:
    k = ("search", f, None, None, None)
    rows.append([f"Suche \"{n}\" {SHORT[f]}: ms erster Lauf / Median"]
                + [f'{fmt(by[k][e]["first_ms"])} / {fmt(by[k][e]["median_ms"])}' if e in by[k] else "-" for e in ENG])
    rows.append(["  Treffer"] + [str(by[k].get(e, {}).get("hits", "-")) for e in ENG])
table(["Messung"] + ENG, rows)

print("### Speicher-Spitze (RSS, MB, ganzer Prozess)\n")
rows = []
for label, k in [
    ("Text-PDF oeffnen", ("open", "iso32000.pdf", None, None, None)),
    ("Karte 3x rendern", ("render", "usgs_sf_north.pdf", 0, 3.0, None)),
    ("Scan-Seite 3x rendern", ("render", "scan_cu31924028972333.pdf", 10, 3.0, None)),
    ("756 Miniaturen, 1 Thread", ("thumbs", "iso32000.pdf", None, None, 1)),
    ("536 Scan-Miniaturen, 8 Threads", ("thumbs", "scan_cu31924028972333.pdf", None, None, 8)),
    ("Text aller Seiten (Text-PDF)", ("text", "iso32000.pdf", None, None, None)),
]:
    rows.append([label] + [fmt(by[k].get(e, {}).get("rss_mb")) for e in ENG])
table(["Lauf"] + ENG, rows)

diff = load("diff.jsonl")
if diff:
    print("### Pixelabweichung gegen PDFium (Anteil Pixel mit Kanaldifferenz > 48, in %)\n")
    per = defaultdict(dict)
    for d in diff:
        name = os.path.basename(d["a"])
        eng = d["b"].split("/")[-2]
        per[name][eng] = "fehlt" if d.get("missing") else f'{d["bad_pct"]:.2f}'
    others = ENG[1:]
    table(["Seite"] + others, [[n] + [per[n].get(e, "-") for e in others] for n in sorted(per)])
