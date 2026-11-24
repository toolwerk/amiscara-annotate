#!/usr/bin/env python3
"""PDF mit einem Raster von 10 pt für die Zeitlupenmessung in der App (docs/spikes/stift.md).

Hellgraue Linien alle 10 pt, 0,5 pt stark, wie das Raster der Versuchs-App. Das PDF
kommt in eine Bibliothek der App; die Freihand wird darauf mit Zoom 1 gefilmt.
"""

import argparse
import sys
from pathlib import Path

SPACING = 10


def raster_pdf(width: int, height: int) -> bytes:
    lines = ["0.8 0.8 0.8 RG", "0.5 w"]
    for x in range(0, width + 1, SPACING):
        lines.append(f"{x} 0 m {x} {height} l S")
    for y in range(0, height + 1, SPACING):
        lines.append(f"0 {y} m {width} {y} l S")
    content = "\n".join(lines).encode("ascii")
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R >>".encode("ascii"),
        b"<< /Length " + str(len(content)).encode("ascii") + b" >>\nstream\n" + content + b"\nendstream",
    ]
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += f"{number} 0 obj\n".encode("ascii") + body + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode("ascii")
    for offset in offsets:
        out += f"{offset:010d} 00000 n \n".encode("ascii")
    out += f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode("ascii")
    return bytes(out)


def main():
    parser = argparse.ArgumentParser(description="PDF mit 10-pt-Raster für die Zeitlupenmessung")
    parser.add_argument("datei", nargs="?", type=Path, default=Path("raster.pdf"))
    parser.add_argument("--breite", type=int, default=595, help="Breite der Seite in pt (A4: 595)")
    parser.add_argument("--hoehe", type=int, default=842, help="Höhe der Seite in pt (A4: 842)")
    args = parser.parse_args()
    if args.breite <= 0 or args.hoehe <= 0:
        parser.error("Breite und Höhe müssen größer als 0 sein")
    args.datei.write_bytes(raster_pdf(args.breite, args.hoehe))
    print(f"{args.datei}: {args.breite} x {args.hoehe} pt, Raster {SPACING} pt")
    return 0


if __name__ == "__main__":
    sys.exit(main())
