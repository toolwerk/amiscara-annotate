#!/usr/bin/env python3
"""Erzeugt das App-Icon von Amiscara Annotate als SVG und Icon-Composer-Dokument.

Raster wie bei Amiscara Edit und Connect. Aufruf (meist über scripts/icon.sh):
  build.py --konzepte   schreibt die Entwürfe a bis d, Übersicht und Logo nach konzepte/
  build.py              schreibt Ebenen, icon.svg, apple/AppIcon.icon und Vorschauen
                        für den Entwurf GEWAEHLT

Ausgabe ist deterministisch: feste Reihenfolge, feste Nachkommastellen.
"""

import json
import shutil
import sys
from pathlib import Path

HIER = Path(__file__).resolve().parent

# Gewählter Entwurf (2026-11-20): "d" Seite mit Eselsohr und markierter Zeile.
GEWAEHLT = "d"

FARBEN = {
    "hell": dict(grund=("#E6F4F3", "#BFE3E0"), hinten=("#0C6B66", .30), mitte=("#3AA6A0", .45),
                 vorn=("#0C6B66", .92), symbol="#FFFFFF", punkt="#FF9500", text="#0C2B2A"),
    "dunkel": dict(grund=("#0D2B2C", "#051516"), hinten=("#3AA6A0", .22), mitte=("#3AA6A0", .34),
                   vorn=("#1F8C86", .92), symbol="#F2FBFA", punkt="#FF9F0A", text="#F2FBFA"),
}

S = 40  # Strichstärke

# Formen, gemeinsam für die Entwürfe und die Ebenen
FENSTER_HINTEN = 'x="327" y="200" width="560" height="430" rx="72"'
FENSTER_MITTE = 'x="232" y="295" width="560" height="430" rx="72"'
PUNKT = 'cx="805" cy="282" r="38"'


def line(x1, y1, x2, y2, w=S):
    return f'<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" stroke-width="{w}" stroke-linecap="round"/>'


def symbol_a(c):
    # Markierte Zeile: Leuchtmarker-Band hinter der mittleren Zeile
    return (f'<rect x="187" y="548" width="460" height="104" rx="20" fill="{c.get("marker", c["punkt"])}" stroke="none"/>'
            + line(217, 510, 617, 510) + line(217, 690, 440, 690)
            + f'<g stroke="{c.get("tinte", FARBEN_AKT["vorn"][0])}">' + line(232, 600, 602, 600, 26) + '</g>')


def symbol_b(c):
    # Randnotiz: Textzeilen links, Sprechblase rechts
    bubble = ('<path d="M500 470 H640 Q664 470 664 494 V574 Q664 598 640 598 H560 L520 636 L526 598 H500 '
              'Q476 598 476 574 V494 Q476 470 500 470 Z" stroke="none"/>')
    return (line(217, 510, 420, 510) + line(217, 600, 420, 600) + line(217, 690, 617, 690) + bubble
            + f'<g stroke="{FARBEN_AKT["vorn"][0]}" stroke-width="22" stroke-linecap="round">'
              '<line x1="516" y1="512" x2="624" y2="512"/><line x1="516" y1="556" x2="590" y2="556"/></g>')


def symbol_c(c):
    # Kringel: handgezogener Ring um ein Wort, darunter Wellenlinie
    ring = ('<path d="M430 548 C340 540 262 562 262 604 C262 646 340 662 420 660 C510 658 578 640 578 600 '
            'C578 566 520 548 452 546 C412 545 376 550 344 560" fill="none" stroke-width="24" stroke-linecap="round"/>')
    welle = ('<path d="M400 712 q25 -22 50 0 t50 0 t50 0 t50 0" fill="none" stroke-width="22" '
             'stroke-linecap="round" stroke-linejoin="round"/>')
    return line(217, 490, 617, 490) + line(330, 604, 510, 604) + line(217, 710, 360, 710) + ring + welle


# Teile des Entwurfs d, gemeinsam für die Entwürfe und die Ebenen
MARKER_D = 'x="187" y="573" width="336" height="104" rx="20"'


def zeilen_d():
    return line(217, 535, 540, 535) + line(217, 715, 617, 715)


def tinte_d():
    return line(232, 625, 478, 625, 26)


def symbol_d(c):
    # Seite mit Eselsohr und Markerstrich (vorderes Fenster wird zur Seite)
    return (f'<rect {MARKER_D} fill="{c.get("marker", c["punkt"])}" stroke="none"/>'
            + zeilen_d()
            + f'<g stroke="{c.get("tinte", FARBEN_AKT["vorn"][0])}">' + tinte_d() + '</g>')


ENTWUERFE = {
    "a": ("Markierte Zeile", symbol_a, False),
    "b": ("Randnotiz", symbol_b, False),
    "c": ("Kringel und Welle", symbol_c, False),
    "d": ("Seite mit Eselsohr", symbol_d, True),
}

FARBEN_AKT = None


OHR = 130  # Kante des Eselsohrs
OHR_DECKKRAFT = 0.55


def seite_pfad():
    # Seite: oben rechts abgeschnitten
    k = OHR
    return f'M209 390 H{697-k} L697 {390+k} V748 Q697 820 625 820 H209 Q137 820 137 748 V462 Q137 390 209 390 Z'


def ohr_pfad():
    k = OHR
    return f'M{697-k} 390 V{390+k-24} Q{697-k} {390+k} {697-k+24} {390+k} H697 Z'


def vorn(c, eselsohr):
    fill, op = c["vorn"]
    if not eselsohr:
        return f'<rect x="137" y="390" width="560" height="430" rx="72" fill="{fill}" fill-opacity="{op}"/>'
    # Das Ohr liegt als hellere Fläche auf der Seite
    return (f'<path d="{seite_pfad()}" fill="{fill}" fill-opacity="{op}"/>'
            f'<path d="{ohr_pfad()}" fill="{c["symbol"]}" fill-opacity="{OHR_DECKKRAFT}"/>')


def icon(key, modus, gid=None):
    global FARBEN_AKT
    c = FARBEN[modus]
    FARBEN_AKT = c
    _, fn, ohr = ENTWUERFE[key]
    gid = gid or f"g{key}{modus}"
    return (f'<defs><linearGradient id="{gid}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{c["grund"][0]}"/>'
            f'<stop offset="1" stop-color="{c["grund"][1]}"/></linearGradient></defs>'
            f'<rect x="32" y="32" width="960" height="960" rx="216" fill="url(#{gid})"/>'
            f'<rect {FENSTER_HINTEN} fill="{c["hinten"][0]}" fill-opacity="{c["hinten"][1]}"/>'
            f'<rect {FENSTER_MITTE} fill="{c["mitte"][0]}" fill-opacity="{c["mitte"][1]}"/>'
            + vorn(c, ohr)
            + f'<g fill="{c["symbol"]}" stroke="{c["symbol"]}">{fn(c)}</g>'
            f'<circle {PUNKT} fill="{c["punkt"]}"/>')


def svg(inner, w=1024, h=1024, bg=None):
    b = f'<rect width="{w}" height="{h}" fill="{bg}"/>' if bg else ""
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">{b}{inner}</svg>\n'


def mono(key):
    # Einfarbige Fassung für Menüleiste und Tray: vorderes Fenster als Umriss plus Symbol
    global FARBEN_AKT
    c = dict(FARBEN["dunkel"], symbol="#000000", vorn=("#000000", 1), marker="#8A8F94")
    FARBEN_AKT = dict(c, vorn=("#000000", 1))
    _, fn, ohr = ENTWUERFE[key]
    if ohr:
        rahmen = (f'<path d="{seite_pfad()} M{697-OHR} 390 V{390+OHR}H697" '
                  'fill="none" stroke="#000" stroke-width="44" stroke-linejoin="round"/>')
    else:
        rahmen = '<rect x="137" y="390" width="560" height="430" rx="72" fill="none" stroke="#000" stroke-width="44"/>'
    inhalt = fn(dict(c, symbol="#000000", marker="#9AA0A6", tinte="#000000"))
    if key == "b":  # Blase im Umriss: Linien in der Blase weiß
        inhalt = inhalt.replace(f'stroke="#000000" stroke-width="22"', 'stroke="#FFFFFF" stroke-width="22"')
    return f'<g transform="translate(-137 -390) scale(1)">{rahmen}<g fill="#000" stroke="#000">{inhalt}</g></g>'


def konzepte():
    ziel = HIER / "konzepte"
    ziel.mkdir(exist_ok=True)
    for k in ENTWUERFE:
        for m in FARBEN:
            (ziel / f"{k}-{m}.svg").write_text(svg(icon(k, m)))
        (ziel / f"{k}-mono.svg").write_text(svg(mono(k), 560, 430))

    # Übersicht: je Entwurf dunkel, hell, mono und klein (64 px)
    W, ZH = 1720, 420
    parts = []
    for i, (k, (name, _, _)) in enumerate(ENTWUERFE.items()):
        y = 40 + i * ZH
        parts.append(f'<text x="40" y="{y+20}" font-family="Helvetica Neue" font-size="28" font-weight="600" fill="#F2FBFA">'
                     f'{k.upper()} {name}</text>')
        parts.append(f'<g transform="translate(40 {y+40}) scale(0.33)">{icon(k, "dunkel", f"o{k}d")}</g>')
        parts.append(f'<g transform="translate(400 {y+40}) scale(0.33)">{icon(k, "hell", f"o{k}h")}</g>')
        parts.append(f'<rect x="760" y="{y+50}" width="320" height="320" rx="40" fill="#E9ECEF"/>'
                     f'<g transform="translate(800 {y+130}) scale(0.43)">{mono(k)}</g>')
        for j, px in enumerate((128, 64, 32)):
            s = px / 1024
            parts.append(f'<g transform="translate({1120 + j*150} {y+150}) scale({s})">{icon(k, "dunkel", f"s{k}{px}")}</g>')
    (ziel / "overview.svg").write_text(svg("".join(parts), W, 40 + 4 * ZH, "#1B1D1F"))

    # Logo-Lockup für Entwurf a und d, dunkel und hell
    lock = []
    for i, k in enumerate(("a", "d")):
        for j, m in enumerate(("dunkel", "hell")):
            c = FARBEN[m]
            x, y = 40 + j * 900, 40 + i * 260
            bg = "#0F1011" if m == "dunkel" else "#FFFFFF"
            lock.append(f'<rect x="{x}" y="{y}" width="860" height="220" rx="24" fill="{bg}"/>'
                        f'<g transform="translate({x+30} {y+30}) scale(0.156)">{icon(k, m, f"l{k}{m}")}</g>'
                        f'<text x="{x+220}" y="{y+128}" font-family="Helvetica Neue" font-size="64" fill="{c["text"]}">'
                        f'<tspan font-weight="300">Amiscara</tspan><tspan dx="18" font-weight="700">Annotate</tspan></text>')
    (ziel / "logo.svg").write_text(svg("".join(lock), 1840, 560, "#2A2D30"))
    print(f"Entwürfe geschrieben: {ziel}")


def ebenen():
    """Die Ebenen des Entwurfs d als SVG-Fragmente (weiß, ohne Farbe), von hinten nach vorn."""
    return {
        "1-pane-back": f'<rect {FENSTER_HINTEN}/>',
        "2-pane-mid": f'<rect {FENSTER_MITTE}/>',
        "3-page-front": f'<path d="{seite_pfad()}"/>',
        "4-ear": f'<path d="{ohr_pfad()}"/>',
        "5-marker": f'<rect {MARKER_D}/>',
        "6-lines": f'<g stroke="#FFFFFF">{zeilen_d()}</g>',
        "7-ink": f'<g stroke="#FFFFFF">{tinte_d()}</g>',
        "8-dot": f'<circle {PUNKT}/>',
    }


def ebene_svg(inhalt):
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" '
        'width="1024" height="1024">\n'
        f'<g fill="#FFFFFF">{inhalt}</g>\n</svg>\n'
    )


def farbe_composer(hexfarbe):
    h = hexfarbe.lstrip("#")
    r, g, b = (int(h[i : i + 2], 16) / 255 for i in (0, 2, 4))
    return f"extended-srgb:{r:.5f},{g:.5f},{b:.5f},1.00000"


def farbe_und_deckkraft(c, ebene):
    """Farbe und Deckkraft einer Ebene in einem Aussehen (hell oder dunkel)."""
    return {
        "1-pane-back": c["hinten"],
        "2-pane-mid": c["mitte"],
        "3-page-front": c["vorn"],
        "4-ear": (c["symbol"], OHR_DECKKRAFT),
        "5-marker": (c["punkt"], 1.0),
        "6-lines": (c["symbol"], 1.0),
        # Der Text auf der Markierung hat die Farbe der Seite, ohne deren Deckkraft.
        "7-ink": (c["vorn"][0], 1.0),
        "8-dot": (c["punkt"], 1.0),
    }[ebene]


def composer_dokument():
    hell, dunkel = FARBEN["hell"], FARBEN["dunkel"]

    def verlauf(c):
        return {"linear-gradient": [farbe_composer(c["grund"][0]), farbe_composer(c["grund"][1])]}

    def ebene(name, glas):
        fh, ah = farbe_und_deckkraft(hell, name)
        fd, ad = farbe_und_deckkraft(dunkel, name)
        return {
            "name": name,
            "image-name": f"{name}.svg",
            "glass": glas,
            "fill-specializations": [
                {"value": {"solid": farbe_composer(fh)}},
                {"appearance": "dark", "value": {"solid": farbe_composer(fd)}},
            ],
            "opacity-specializations": [
                {"value": ah},
                {"appearance": "dark", "value": ad},
            ],
        }

    def gruppe(layers, trans):
        return {
            "layers": layers,
            "shadow": {"kind": "neutral", "opacity": 0.5},
            "translucency": {"enabled": True, "value": trans},
        }

    # Höchstens vier Gruppen; Gruppen und Ebenen stehen von vorn nach hinten.
    return {
        "fill-specializations": [
            {"value": verlauf(hell)},
            {"appearance": "dark", "value": verlauf(dunkel)},
        ],
        "groups": [
            gruppe([ebene("8-dot", True)], 0.2),
            gruppe(
                [
                    ebene("7-ink", False),
                    ebene("6-lines", False),
                    ebene("5-marker", False),
                    ebene("4-ear", False),
                    ebene("3-page-front", True),
                ],
                0.1,
            ),
            gruppe([ebene("2-pane-mid", True)], 0.5),
            gruppe([ebene("1-pane-back", True)], 0.7),
        ],
        "supported-platforms": {"squares": "shared"},
    }


def schreibe(pfad, text):
    pfad.parent.mkdir(parents=True, exist_ok=True)
    pfad.write_text(text, encoding="utf-8")


def fertig():
    if GEWAEHLT != "d":
        raise SystemExit("Ebenen gibt es nur für den Entwurf d.")
    teile = ebenen()
    # Beide Ordner gehören ganz dem Skript, alte Ebenen bleiben so nicht liegen.
    for ordner in (HIER / "layers", HIER / "apple" / "AppIcon.icon"):
        if ordner.exists():
            shutil.rmtree(ordner)
    paket = HIER / "apple" / "AppIcon.icon"
    for name, inhalt in teile.items():
        schreibe(HIER / "layers" / f"{name}.svg", ebene_svg(inhalt))
        schreibe(paket / "Assets" / f"{name}.svg", ebene_svg(inhalt))
    schreibe(paket / "icon.json", json.dumps(composer_dokument(), indent=2) + "\n")

    # Flaches Icon (dunkel), z. B. für Dokumentation und als Quelle für die Desktop-Icons
    schreibe(HIER / "icon.svg", svg(icon(GEWAEHLT, "dunkel", "flach")))

    # Vorschauen
    def platziert(markup, x, y, groesse):
        return f'<g transform="translate({x} {y}) scale({groesse / 1024})">{markup}</g>'

    groessen = (16, 32, 48, 64, 96, 128, 256)
    breite = sum(g + 24 for g in groessen) + 24
    teile_svg = []
    for reihe, m in enumerate(("hell", "dunkel")):
        hg = "#F4F4F4" if m == "hell" else "#2B2B2B"
        y = reihe * (256 + 48)
        teile_svg.append(f'<rect x="0" y="{y}" width="{breite}" height="{256 + 48}" fill="{hg}"/>')
        x = 24
        for g in groessen:
            teile_svg.append(platziert(icon(GEWAEHLT, m, f"v{m}{g}"), x, y + 24, g))
            x += g + 24
    schreibe(HIER / "preview-sizes.svg", svg("".join(teile_svg), breite, 2 * (256 + 48)))
    gross = platziert(icon(GEWAEHLT, "hell", "grossh"), 0, 0, 1024)
    gross += platziert(icon(GEWAEHLT, "dunkel", "grossd"), 1024, 0, 512)
    schreibe(HIER / "preview-large.svg", svg(gross, 1536, 1024, "#F4F4F4"))
    print(f"Icon geschrieben (Entwurf {GEWAEHLT}) in {HIER}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--konzepte"]:
        konzepte()
    elif not sys.argv[1:]:
        fertig()
    else:
        raise SystemExit("Aufruf: build.py [--konzepte]")
