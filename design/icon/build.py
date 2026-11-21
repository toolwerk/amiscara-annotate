#!/usr/bin/env python3
"""Icon-Entwürfe für Amiscara Annotate im Raster von Amiscara Edit/Connect."""

# Gewählter Entwurf (2026-11-20): "d" Seite mit Eselsohr und markierter Zeile.
GEWAEHLT = "d"
from pathlib import Path

OUT = Path(__file__).resolve().parent / "konzepte"
OUT.mkdir(exist_ok=True)

FARBEN = {
    "hell": dict(grund=("#E6F4F3", "#BFE3E0"), hinten=("#0C6B66", .30), mitte=("#3AA6A0", .45),
                 vorn=("#0C6B66", .92), symbol="#FFFFFF", punkt="#FF9500", text="#0C2B2A"),
    "dunkel": dict(grund=("#0D2B2C", "#051516"), hinten=("#3AA6A0", .22), mitte=("#3AA6A0", .34),
                   vorn=("#1F8C86", .92), symbol="#F2FBFA", punkt="#FF9F0A", text="#F2FBFA"),
}

S = 40  # Strichstärke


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


def symbol_d(c):
    # Seite mit Eselsohr und Markerstrich (vorderes Fenster wird zur Seite)
    return (f'<rect x="187" y="573" width="336" height="104" rx="20" fill="{c.get("marker", c["punkt"])}" stroke="none"/>'
            + line(217, 535, 540, 535) + line(217, 715, 617, 715)
            + f'<g stroke="{c.get("tinte", FARBEN_AKT["vorn"][0])}">' + line(232, 625, 478, 625, 26) + '</g>')


ENTWUERFE = {
    "a": ("Markierte Zeile", symbol_a, False),
    "b": ("Randnotiz", symbol_b, False),
    "c": ("Kringel und Welle", symbol_c, False),
    "d": ("Seite mit Eselsohr", symbol_d, True),
}

FARBEN_AKT = None


def vorn(c, eselsohr):
    fill, op = c["vorn"]
    if not eselsohr:
        return f'<rect x="137" y="390" width="560" height="430" rx="72" fill="{fill}" fill-opacity="{op}"/>'
    # Seite: oben rechts abgeschnitten, Ohr als hellere Fläche
    k = 130
    p = (f'M209 390 H{697-k} L697 {390+k} V748 Q697 820 625 820 H209 Q137 820 137 748 V462 Q137 390 209 390 Z')
    ohr = f'M{697-k} 390 V{390+k-24} Q{697-k} {390+k} {697-k+24} {390+k} H697 Z'
    return (f'<path d="{p}" fill="{fill}" fill-opacity="{op}"/>'
            f'<path d="{ohr}" fill="{c["symbol"]}" fill-opacity="0.55"/>')


def icon(key, modus, gid=None):
    global FARBEN_AKT
    c = FARBEN[modus]
    FARBEN_AKT = c
    _, fn, ohr = ENTWUERFE[key]
    gid = gid or f"g{key}{modus}"
    return (f'<defs><linearGradient id="{gid}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{c["grund"][0]}"/>'
            f'<stop offset="1" stop-color="{c["grund"][1]}"/></linearGradient></defs>'
            f'<rect x="32" y="32" width="960" height="960" rx="216" fill="url(#{gid})"/>'
            f'<rect x="327" y="200" width="560" height="430" rx="72" fill="{c["hinten"][0]}" fill-opacity="{c["hinten"][1]}"/>'
            f'<rect x="232" y="295" width="560" height="430" rx="72" fill="{c["mitte"][0]}" fill-opacity="{c["mitte"][1]}"/>'
            + vorn(c, ohr)
            + f'<g fill="{c["symbol"]}" stroke="{c["symbol"]}">{fn(c)}</g>'
            f'<circle cx="805" cy="282" r="38" fill="{c["punkt"]}"/>')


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
        k = 130
        rahmen = (f'<path d="M209 390 H{697-k} L697 {390+k} V748 Q697 820 625 820 H209 Q137 820 137 748 V462 Q137 390 209 390 Z '
                  f'M{697-k} 390 V{390+k}H697" fill="none" stroke="#000" stroke-width="44" stroke-linejoin="round"/>')
    else:
        rahmen = '<rect x="137" y="390" width="560" height="430" rx="72" fill="none" stroke="#000" stroke-width="44"/>'
    inhalt = fn(dict(c, symbol="#000000", marker="#9AA0A6", tinte="#000000"))
    if key == "b":  # Blase im Umriss: Linien in der Blase weiß
        inhalt = inhalt.replace(f'stroke="#000000" stroke-width="22"', 'stroke="#FFFFFF" stroke-width="22"')
    return f'<g transform="translate(-137 -390) scale(1)">{rahmen}<g fill="#000" stroke="#000">{inhalt}</g></g>'


for k in ENTWUERFE:
    for m in FARBEN:
        (OUT / f"{k}-{m}.svg").write_text(svg(icon(k, m)))
    (OUT / f"{k}-mono.svg").write_text(svg(mono(k), 560, 430))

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
(OUT / "overview.svg").write_text(svg("".join(parts), W, 40 + 4 * ZH, "#1B1D1F"))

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
(OUT / "logo.svg").write_text(svg("".join(lock), 1840, 560, "#2A2D30"))
print("ok")
