#!/usr/bin/env python3
"""Baut das Gesamt-PDF aus Konzept, Funktionen, Datenkonzept, Umsetzungsplan und Prüfbericht mit den Mockups.

Ablauf:
1. tools/pdf/screenshots.py erzeugt die Bilder (falls --no-shots nicht gesetzt).
2. Die drei Markdown-Dateien werden zu einem Dokument zusammengefügt, die
   Mockups an den passenden Abschnitten eingefügt.
3. pandoc mit xelatex erzeugt docs/Rileyo-Konzept.pdf in A4.

Aufruf: python3 tools/pdf/build.py [--no-shots]
"""
import datetime
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
HERE = ROOT / "tools" / "pdf"
BUILD = HERE / "build"
IMG = BUILD / "img"
DOCS = ROOT / "docs"
OUT = DOCS / "Amiscara-Annotate-Konzept.pdf"
VERSION = "0.2"

# Welche Mockups an welchen Abschnitt gehören (Überschrift beginnt mit ...).
PLACEMENT = {
    "konzept.md": {
        "### 6.1 Erster Start": ["erster-start"],
        "### 6.2 Lesen und markieren": ["dokument-mac", "ipad-stift"],
        "### 6.3 Weiterlesen": ["sync"],
        "### 6.4 Export nach Markdown": ["export", "markdown"],
        "### 6.5 Lernen": ["leinwand", "mindmap", "karteikarte", "wiederholung"],
        "### 6.6 Einbetten": ["einbetten"],
        "### 6.7 PDF wurde": ["neue-fassung"],
        "### 6.8 KI fragen": ["ki"],
        "### 6.9 Agent": ["agenten"],
        "## 7. Oberfläche": ["bibliothek", "bibliothek-liste", "geteilt"],
    },
    "features.md": {
        "## 2. Suchen": ["suche"],
        "## 3. Annotieren": ["annotationen"],
        "## 10. KI": ["ki-anbieter"],
    },
    "datenkonzept.md": {
        "## 3. Aufbau einer Bibliothek": ["einstellungen-bibliothek"],
    },
}
TITLES = {"konzept.md": "Fachliches Konzept", "features.md": "Funktionen", "datenkonzept.md": "Datenkonzept",
          "umsetzungsplan.md": "Umsetzungsplan",
          "pruefbericht.md": "Prüfbericht zu Version 0.1"}
REPLACE_TEXT = [("pruefbericht.md", "Kapitel „Prüfbericht“"), ("umsetzungsplan.md", "Kapitel „Umsetzungsplan“"), ("datenkonzept.md", "Kapitel „Datenkonzept“"), ("features.md", "Kapitel „Funktionen“"),
                ("konzept.md", "Kapitel „Fachliches Konzept“"), ("den Mockups", "den Abbildungen")]
REPLACE_CHARS = {"✓": "ja", "✕": "nein", "✦": "KI:", "⚠": "Achtung:", "▾": "", "›": ">"}


def screen_titles():
    html = (DOCS / "mockups" / "index.html").read_text(encoding="utf-8")
    return dict(re.findall(r'<section class="screen" id="([^"]+)" data-title="([^"]+)"', html))


def figure(sid, titles):
    return f"![Mockup: {titles[sid]}](img/{sid}.png)\n"


def prepare(name, titles, used):
    text = (DOCS / name).read_text(encoding="utf-8")
    text = re.sub(r"\[([^\]]+)\]\((?!https?:)[^)]+\)", r"\1", text)  # lokale Links entfernen
    lines = text.splitlines()
    lines[0] = "# " + TITLES[name]
    # Stand-Zeile direkt unter der Überschrift weglassen, die Version steht auf dem Titelblatt
    if len(lines) > 2 and lines[2].startswith(("Version ", "Stand: ")):
        lines[2] = re.sub(r"^.*?\d{4}-\d{2}-\d{2}\.\s*", "", lines[2])
    out, i = [], 0
    headings = [(k, len(k.split()[0])) for k in PLACEMENT.get(name, {})]
    pending = []  # (level, ids)
    for line in lines:
        m = re.match(r"^(#+) ", line)
        if m:
            level = len(m.group(1))
            while pending and pending[-1][0] >= level:
                _, ids = pending.pop()
                out.append("")
                out.extend(figure(s, titles) for s in ids)
            for key, klevel in headings:
                if line.startswith(key):
                    ids = PLACEMENT[name][key]
                    used.update(ids)
                    pending.append((klevel, ids))
        out.append(line)
    while pending:
        _, ids = pending.pop()
        out.append("")
        out.extend(figure(s, titles) for s in ids)
    text = "\n".join(out) + "\n"
    # Prio-Tabellen: schmale Mittelspalte
    text = text.replace("| Funktion | Stufe | Umsetzung |\n|---|---|---|",
                        "| Funktion | Stufe | Umsetzung |\n|----------------------|----|----------------------|")
    # Überblick im Umsetzungsplan: breite Inhaltsspalte
    text = text.replace("| Stufe | Meilenstein | Inhalt |\n|---|---|---|",
                        "| Stufe | Meilenstein | Inhalt |\n|-----|--------------|---------------------------------------------|")
    text = re.sub(r"^- \[[ x]\] ", "- ", text, flags=re.M)  # Aufgabenlisten ohne Kästchen-Glyphe
    for a, b in REPLACE_TEXT:
        text = text.replace(a, b)
    for a, b in REPLACE_CHARS.items():
        text = text.replace(a, b)
    return text


def main():
    if "--no-shots" not in sys.argv:
        subprocess.run([sys.executable, str(HERE / "screenshots.py"), str(IMG)], check=True)
    titles = screen_titles()
    used = set()
    parts = [prepare(n, titles, used) for n in ("konzept.md", "features.md", "datenkonzept.md", "umsetzungsplan.md", "pruefbericht.md")]
    rest = [s for s in titles if s not in used]
    if rest:
        parts.append("# Weitere Ansichten\n\n" + "\n".join(figure(s, titles) for s in rest))
    BUILD.mkdir(parents=True, exist_ok=True)
    md = BUILD / "gesamt.md"
    md.write_text("\n\n".join(parts), encoding="utf-8")
    today = datetime.date.today()
    months = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August",
              "September", "Oktober", "November", "Dezember"]
    date = f"Version {VERSION}, Stand {today.day}. {months[today.month - 1]} {today.year}"
    font = "Extension=.ttf,Path={},UprightFont=*-Regular,BoldFont=*-Bold,ItalicFont=*-Italic,BoldItalicFont=*-BoldItalic".format(
        str(pathlib.Path.home() / "Library" / "Fonts") + "/")
    cmd = [
        "pandoc", str(md), "-o", str(OUT), "--resource-path", str(BUILD),
        "--pdf-engine=xelatex", "--top-level-division=chapter",
        "-V", "documentclass=scrreprt", "-V", "classoption=oneside",
        "-V", "papersize=a4", "-V", "geometry:margin=2cm",
        "-V", "mainfont=Roboto", "-V", f"mainfontoptions={font}",
        "-V", "monofont=DejaVu Sans Mono", "-V", "monofontoptions=Scale=0.85",
        "-V", "lang=de-DE", "-V", "fontsize=10pt", "-V", "parskip=half",
        "-V", "colorlinks=true", "-V", "linkcolor=black", "-V", "urlcolor=NavyBlue",
        "-H", str(HERE / "header.tex"), "--toc", "--toc-depth=2",
        "--metadata", "title=Amiscara Annotate",
        "--metadata", "subtitle=Konzept, Funktionen, Datenkonzept, Umsetzungsplan und Prüfbericht",
        "--metadata", "author=Frank Neumann-Staude",
        "--metadata", f"date={date}",
    ]
    if "--verbose" in sys.argv:
        cmd.append("--verbose")
    subprocess.run(cmd, check=True)
    print(f"{OUT} erstellt, {len(titles)} Mockups, davon {len(used)} im Text")


if __name__ == "__main__":
    main()
