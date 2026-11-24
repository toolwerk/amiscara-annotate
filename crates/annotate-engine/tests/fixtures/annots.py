#!/usr/bin/env python3
"""Writes annots.pdf: one page with text and annotations of many kinds (see README.md).

Run from this folder: python3 annots.py
"""

PAGE = b"BT /F1 20 Tf 20 150 Td (Hallo Welt) Tj ET"


def stream(dictionary: bytes, data: bytes) -> bytes:
    return dictionary[:-2] + b" /Length %d >>\nstream\n" % len(data) + data + b"\nendstream"


def form(bbox: bytes, data: bytes) -> bytes:
    return stream(b"<< /Type /XObject /Subtype /Form /BBox " + bbox + b" >>", data)


# Objects from 1; annotations start at 6 in the order of /Annots.
annots = [
    # 0: highlight over "Hallo" with /NM, note, author, time, opacity, a pop-up and an
    # appearance in the color of /C.
    b"<< /Type /Annot /Subtype /Highlight /NM (hl-1) /Rect [19 146 66 166]"
    b" /QuadPoints [19 166 66 166 19 146 66 146] /C [1 0 0] /CA 0.5"
    b" /Contents (Wichtig) /T (Anna) /M (D:20240102030405+01'00')"
    b" /Popup 7 0 R /AP << /N 21 0 R >> >>",
    # 1: its pop-up.
    b"<< /Type /Annot /Subtype /Popup /Rect [70 120 170 170] /Parent 6 0 R >>",
    # 2: note without /NM.
    b"<< /Type /Annot /Subtype /Text /Rect [200 150 220 170] /C [0 0 1]"
    b" /Contents (Eine Notiz) >>",
    # 3 and 4: two squares with the same /NM; the second has only an appearance (blue,
    # filled, line width 4), no /C.
    b"<< /Type /Annot /Subtype /Square /NM (sq) /Rect [20 20 80 60] /C [0 1 0]"
    b" /Border [0 0 3] >>",
    b"<< /Type /Annot /Subtype /Square /NM (sq) /Rect [100 20 160 60]"
    b" /AP << /N 22 0 R >> >>",
    # 5: circle.
    b"<< /Type /Annot /Subtype /Circle /Rect [20 65 60 95] /C [1 0 1] >>",
    # 6: ink, one stroke.
    b"<< /Type /Annot /Subtype /Ink /Rect [28 98 52 112] /InkList [[30 100 40 110 50 100]]"
    b" /C [0 0 0] /Border [0 0 2] >>",
    # 7: line.
    b"<< /Type /Annot /Subtype /Line /Rect [198 18 282 82] /L [200 20 280 80] /C [1 0 0] >>",
    # 8: polygon, 9: polyline.
    b"<< /Type /Annot /Subtype /Polygon /Rect [198 98 242 132]"
    b" /Vertices [200 100 240 100 220 130] /C [0 0 1] >>",
    b"<< /Type /Annot /Subtype /PolyLine /Rect [238 98 282 122]"
    b" /Vertices [240 100 260 120 280 100] /C [0 1 0] >>",
    # 10: text box, blue text in 14 pt.
    b"<< /Type /Annot /Subtype /FreeText /Rect [100 140 190 170]"
    b" /DA (0 0 1 rg /Helv 14 Tf) /Contents (Kasten) >>",
    # 11: stamp.
    b"<< /Type /Annot /Subtype /Stamp /Rect [240 150 290 190] /Name /Approved >>",
    # 12: hidden text box.
    b"<< /Type /Annot /Subtype /FreeText /F 2 /Rect [100 100 190 130]"
    b" /DA (/Helv 10 Tf 0 g) /Contents (Versteckt) >>",
    # 13: link.
    b"<< /Type /Annot /Subtype /Link /Rect [20 145 120 170]"
    b" /A << /S /URI /URI (https://example.org) >> >>",
    # 14: highlight without text below.
    b"<< /Type /Annot /Subtype /Highlight /Rect [200 175 220 190]"
    b" /QuadPoints [200 190 220 190 200 175 220 175] /C [1 1 0] >>",
]
assert len(annots) == 15
refs = b" ".join(b"%d 0 R" % (6 + i) for i in range(len(annots)))
objects = [
    b"<< /Type /Catalog /Pages 2 0 R >>",
    b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R"
    b" /Resources << /Font << /F1 5 0 R >> >> /Annots [" + refs + b"] >>",
    stream(b"<< >>", PAGE),
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    *annots,
    form(b"[0 0 47 20]", b"1 0 0 rg 0 0 47 20 re f"),
    form(b"[0 0 60 40]", b"0 0 1 RG 0 0 1 rg 4 w 2 2 56 36 re B"),
]

out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
offsets = []
for number, body in enumerate(objects, start=1):
    offsets.append(len(out))
    out += b"%d 0 obj\n" % number + body + b"\nendobj\n"
xref = len(out)
out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
for offset in offsets:
    out += b"%010d 00000 n \n" % offset
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
with open("annots.pdf", "wb") as file:
    file.write(out)
