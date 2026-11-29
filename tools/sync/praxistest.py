#!/usr/bin/env python3
"""Hilfsmittel für den Praxistest des Abgleichs über Nextcloud (#41).

Anleitung: docs/praxistest-nextcloud.md. Nur Python-Standardbibliothek (ab 3.9),
damit das Skript auch auf dem zweiten Rechner ohne Einrichtung läuft.

  testdaten <bibliothek>        legt eine kleine Testbibliothek mit Text-PDFs an und
                                daneben <bibliothek>-Material mit der zweiten Fassung
                                eines PDFs und einer Kopie dieses Skripts
  pruefen <bibliothek>          prüft den Begleitordner „Amiscara Annotate“ und gibt
                                eine Prüfsumme der Logs aus (Exit 1 bei Befunden)
  format <bibliothek> <v>       setzt die Formatversion in library.json (Schritt
                                „Nur zum Lesen“; danach wieder auf 1)
  selbsttest                    prüft das Skript selbst (läuft in scripts/check.sh)
"""

import hashlib
import json
import os
import re
import shutil
import sys
import tempfile
import textwrap
from datetime import datetime, timezone
from pathlib import Path

COMPANION = "Amiscara Annotate"
UUID = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
MONTH = re.compile(r"^[1-9][0-9]{3,}-(0[1-9]|1[0-2])\.jsonl$")
STATE = re.compile(r"^([0-9a-f-]{36})\.jsonl\.zst$")


# ---------------------------------------------------------------------------
# Testdaten: einfache Text-PDFs (Helvetica, WinAnsi), ohne Abhängigkeiten.


def pdf_bytes(pages, title, doc_id, instance_id):
    """Ein PDF mit einer Seite je Eintrag in `pages` (Liste von Absätzen)."""

    def esc(text):
        raw = text.encode("cp1252")
        return raw.replace(b"\\", b"\\\\").replace(b"(", b"\\(").replace(b")", b"\\)")

    objects = []  # Inhalt je Objekt, Nummer = Index + 1
    page_ids = []
    objects.append(None)  # 1 Catalog
    objects.append(None)  # 2 Pages
    objects.append(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
    )  # 3 Font
    for paragraphs in pages:
        lines = []
        for paragraph in paragraphs:
            lines.extend(textwrap.wrap(paragraph, 82) or [""])
            lines.append("")
        stream = b"BT /F1 11 Tf 15 TL 56 790 Td"
        for line in lines:
            stream += b" (" + esc(line) + b") Tj T*"
        stream += b" ET"
        objects.append(b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"\nendstream")
        content_no = len(objects)
        objects.append(
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
            b"/Resources << /Font << /F1 3 0 R >> >> /Contents %d 0 R >>" % content_no
        )
        page_ids.append(len(objects))
    objects.append(b"<< /Title (" + esc(title) + b") /Producer (praxistest.py) >>")
    info_no = len(objects)
    objects[0] = b"<< /Type /Catalog /Pages 2 0 R >>"
    kids = b" ".join(b"%d 0 R" % n for n in page_ids)
    objects[1] = b"<< /Type /Pages /Kids [" + kids + b"] /Count %d >>" % len(page_ids)

    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % number + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for offset in offsets:
        out += b"%010d 00000 n \n" % offset
    out += (
        b"trailer\n<< /Size %d /Root 1 0 R /Info %d 0 R /ID [<%s> <%s>] >>\nstartxref\n%d\n%%%%EOF\n"
        % (len(objects) + 1, info_no, doc_id.encode(), instance_id.encode(), xref)
    )
    return bytes(out)


def filler(topic, page, count=3):
    sentences = [
        "Lesen Sie den Abschnitt in Ruhe und notieren Sie offene Fragen am Rand.",
        "Die Beispiele stammen aus einer kleinen Umfrage unter Studierenden.",
        "Wer die Rechenwege selbst nachvollzieht, behält die Begriffe deutlich länger.",
        "Zur Übung eignen sich die Aufgaben am Ende des Kapitels.",
        "Größere Datensätze verhalten sich ähnlich, nur die Rechnung dauert länger.",
        "Achten Sie auf die Einheiten, sonst lassen sich Ergebnisse kaum vergleichen.",
    ]
    out = []
    for i in range(count):
        picked = " ".join(sentences[(page + i + k) % len(sentences)] for k in range(3))
        out.append("%s, Absatz %d.%d: %s" % (topic, page, i + 1, picked))
    return out


MERKSATZ_A = "Merksatz A: Der Median teilt eine geordnete Stichprobe in zwei gleich große Hälften."
MERKSATZ_B = (
    "Merksatz B: Die Standardabweichung misst, wie weit die Werte im Mittel "
    "vom arithmetischen Mittelwert entfernt liegen."
)
MERKSATZ_B2 = MERKSATZ_B.replace("die Werte", "die Messwerte")


def statistik(second):
    pages = [
        ["Skript Statistik für Einsteiger", "Kapitel 1: Worum es geht"] + filler("Kapitel 1", 1),
        ["Kapitel 2: Lagemaße", MERKSATZ_A] + filler("Kapitel 2", 2),
        ["Kapitel 3: Streuungsmaße", MERKSATZ_B2 if second else MERKSATZ_B] + filler("Kapitel 3", 3),
        ["Kapitel 4: Zusammenhänge"] + filler("Kapitel 4", 4),
        ["Kapitel 5: Zusammenfassung"] + filler("Kapitel 5", 5),
    ]
    if second:
        pages.insert(
            0,
            [
                "Vorwort zur zweiten Auflage",
                "Diese Fassung hat ein Vorwort mehr, und in Kapitel 3 ist ein Wort geändert.",
            ]
            + filler("Vorwort", 0, 2),
        )
    return pages


def simple(title, topic, count):
    return [[title] + filler(topic, 1)] + [filler(topic, p) for p in range(2, count + 1)]


# Feste Kennungen, damit beide Fassungen dieselbe PDF-Dokument-ID tragen (neue Fassung,
# kein neues Dokument) und erneutes Anlegen dieselben Bytes ergibt.
STATISTIK_ID = "a1b2c3d4e5f60718293a4b5c6d7e8f90"
DOCUMENTS = [
    ("Skript Statistik.pdf", "Skript Statistik", lambda: statistik(False), STATISTIK_ID, "01"),
    ("Artikel Lernen.pdf", "Artikel Lernen", lambda: simple("Artikel: Lernen mit Pausen", "Artikel", 3),
     "b1b2c3d4e5f60718293a4b5c6d7e8f91", "01"),
    ("Übungsblatt 1.pdf", "Übungsblatt 1", lambda: simple("Übungsblatt 1: Mittelwerte", "Übung", 2),
     "c1b2c3d4e5f60718293a4b5c6d7e8f92", "01"),
    ("Kapitel 2/Skript Wahrscheinlichkeit.pdf", "Skript Wahrscheinlichkeit",
     lambda: simple("Skript Wahrscheinlichkeit", "Wahrscheinlichkeit", 3),
     "d1b2c3d4e5f60718293a4b5c6d7e8f93", "01"),
]


def write_pdf(path, pages, title, doc_id, instance):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(pdf_bytes(pages, title, doc_id, instance.ljust(32, "0")))


def material_of(library):
    return library.parent / (library.name + "-Material")


def cmd_testdaten(library):
    material = material_of(library)
    for folder in (library, material):
        if folder.exists() and (not folder.is_dir() or any(folder.iterdir())):
            die("%s ist nicht leer, nichts angelegt." % folder)
    for name, title, pages, doc_id, instance in DOCUMENTS:
        write_pdf(library / name, pages(), title, doc_id, instance)
    write_pdf(material / "Fassung 2" / "Skript Statistik.pdf", statistik(True), "Skript Statistik",
              STATISTIK_ID, "02")
    shutil.copy2(__file__, material / "praxistest.py")
    print("%d PDFs in %s angelegt." % (len(DOCUMENTS), library))
    print("Zweite Fassung und praxistest.py in %s." % material)


# ---------------------------------------------------------------------------
# Prüfen des Begleitordners.


def utc(ms):
    return datetime.fromtimestamp(ms / 1000, tz=timezone.utc).strftime("%Y-%m-%d %H:%M UTC")


def short(device):
    return device[-4:]


def visible(folder):
    return sorted(p for p in folder.iterdir() if not p.name.startswith("."))


class Report:
    def __init__(self):
        self.findings = []
        self.hints = []

    def finding(self, text):
        self.findings.append(text)

    def hint(self, text):
        self.hints.append(text)


def first_line_json(path):
    """Erste Zeile als JSON-Objekt und Zahl der Zeilen, oder (None, Zeilen)."""
    data = path.read_bytes()
    lines = data.split(b"\n")
    count = len(lines) - (1 if data.endswith(b"\n") else 0)
    try:
        value = json.loads(lines[0].decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        return None, count
    return (value if isinstance(value, dict) else None), count


def check_library_file(comp, report):
    path = comp / "library.json"
    if not path.is_file():
        report.finding("library.json fehlt.")
        return None
    value, count = first_line_json(path)
    if value is None or not isinstance(value.get("id"), str):
        report.finding("library.json trägt in der ersten Zeile keine Kennung.")
        return None
    if count != 1:
        report.finding("library.json hat %d Zeilen statt einer." % count)
    print("library.json: Kennung %s, Format %s" % (value["id"], value.get("v")))
    for other in visible(comp):
        low = other.name.lower()
        if other.is_file() and other.name != "library.json" and low.startswith("library") and low.endswith(".json"):
            copy, _ = first_line_json(other)
            other_id = copy.get("id") if copy else None
            report.hint("Konfliktkopie von library.json: %s (Kennung %s)" % (other.name, other_id))
    if not (comp / "LIESMICH.txt").is_file():
        report.finding("LIESMICH.txt fehlt.")
    return value["id"]


def check_devices(comp, report):
    devices = {}
    folder = comp / "devices"
    if not folder.is_dir():
        report.finding("Ordner devices/ fehlt.")
        return devices
    for path in visible(folder):
        stem = path.name[:-5] if path.name.endswith(".json") else None
        if stem is None or not UUID.match(stem):
            report.finding("Unerwartete Datei in devices/: %s" % path.name)
            continue
        value, _ = first_line_json(path)
        if value is None or not isinstance(value.get("platform"), str):
            report.finding("Geräteeintrag %s ist nicht lesbar." % path.name)
            continue
        devices[stem] = value
    return devices


def check_logs(comp, report):
    """Je Gerät Statistik; prüft Nummernfolge, Kennung in hlc und doppelte Zeiten."""
    logs = {}
    folder = comp / "log"
    if not folder.is_dir():
        report.finding("Ordner log/ fehlt.")
        return logs, []
    seen = {}
    files = []
    for device_dir in visible(folder):
        device = device_dir.name
        if not device_dir.is_dir() or not UUID.match(device):
            report.finding("Unerwarteter Eintrag in log/: %s" % device)
            continue
        info = {"files": 0, "lines": 0, "first": None, "last": None, "latest": 0}
        logs[device] = info
        previous = None
        for path in visible(device_dir):
            rel = "log/%s/%s" % (device, path.name)
            if not MONTH.match(path.name):
                if path.name.endswith(".jsonl"):
                    # Der Store liest sie mit (Datenkonzept 6.5); mit einem Schreiber je
                    # Datei sollte der Client aber keine anlegen, deshalb ein Befund.
                    report.finding("Konfliktkopie eines Logs: %s" % rel)
                else:
                    report.finding("Unerwartete Datei: %s" % rel)
                continue
            data = path.read_bytes()
            files.append((rel, hashlib.sha256(data).hexdigest()))
            info["files"] += 1
            chunks = data.split(b"\n")
            if chunks[-1]:
                report.hint("%s endet ohne Zeilenende (in Übertragung oder Rest)." % rel)
            for number, raw in enumerate(chunks[:-1], start=1):
                where = "%s, Zeile %d" % (rel, number)
                try:
                    line = json.loads(raw.decode("utf-8"))
                    seq = line["seq"]
                    hlc = line["hlc"]
                    ms, counter, owner = hlc
                except (UnicodeDecodeError, ValueError, KeyError, TypeError):
                    # Rest eines abgebrochenen Schreibens, den der Store beim nächsten
                    # Öffnen abschließt; verloren ist nur etwas, wenn danach eine
                    # Nummer fehlt (Befund „Lücke“).
                    report.hint("%s ist keine gültige Logzeile (Rest eines abgebrochenen Schreibens?)." % where)
                    continue
                if owner != device:
                    report.finding("%s trägt die Kennung %s eines anderen Geräts." % (where, owner))
                if previous is None and seq != 1:
                    report.finding("%s: Anfang fehlt (erste Nummer %s statt 1)." % (where, seq))
                if previous is not None and seq != previous + 1:
                    kind = "Lücke" if seq > previous + 1 else "doppelte oder fallende Nummer"
                    report.finding("%s: %s (%s nach %s)." % (where, kind, seq, previous))
                previous = seq
                key = (ms, counter, owner)
                if key in seen:
                    report.finding("%s hat dieselbe Zeit wie %s." % (where, seen[key]))
                seen[key] = where
                info["lines"] += 1
                info["first"] = seq if info["first"] is None else info["first"]
                info["last"] = seq
                info["latest"] = max(info["latest"], ms)
    return logs, files


def state_head(path):
    """Kopf eines verdichteten Stands, wenn Python zstd kann (ab 3.14), sonst None."""
    try:
        from compression import zstd
    except ImportError:
        return None
    try:
        data = zstd.decompress(path.read_bytes())
        head = json.loads(data.split(b"\n", 1)[0].decode("utf-8"))
    except Exception:  # noqa: BLE001 - jeder Fehler heißt: Kopf nicht lesbar
        return {}
    return head if isinstance(head, dict) else {}


def check_states(comp, report, library_id):
    states = {}
    folder = comp / "state"
    if not folder.is_dir():
        return states
    for path in visible(folder):
        match = STATE.match(path.name)
        if not match:
            report.hint("Andere Datei in state/: %s" % path.name)
            continue
        stat = path.stat()
        states[match.group(1)] = (stat.st_size, stat.st_mtime)
        head = state_head(path)
        if head is None:
            continue
        if not head:
            report.finding("Kopf von state/%s ist nicht lesbar." % path.name)
        elif head.get("device") != match.group(1):
            report.finding("state/%s nennt im Kopf das Gerät %s." % (path.name, head.get("device")))
        elif head.get("library") != library_id:
            report.hint("state/%s gehört zur Bibliothek %s, nicht zur gültigen (Stand von vor dem Abgleich?)."
                        % (path.name, head.get("library")))
    return states


def cmd_pruefen(library):
    comp = library / COMPANION
    # Nur der Name: Die Ausgabe landet in Issues, der Pfad nennt den Benutzernamen.
    print("Bibliothek: %s" % library.name)
    if not library.is_dir():
        die("%s ist kein Ordner." % library)
    if not comp.is_dir():
        print("Noch kein Begleitordner „%s“: Er entsteht mit der ersten Markierung." % COMPANION)
        return 0
    report = Report()
    library_id = check_library_file(comp, report)
    devices = check_devices(comp, report)
    logs, files = check_logs(comp, report)
    states = check_states(comp, report, library_id)
    known = {"library.json", "LIESMICH.txt", "devices", "log", "state"}
    for other in visible(comp):
        low = other.name.lower()
        if other.name not in known and not (low.startswith("library") and low.endswith(".json")):
            report.hint("Weitere Datei im Begleitordner: %s" % other.name)

    ids = sorted(set(devices) | set(logs))
    print("Geräte: %d" % len(ids))
    for device in ids:
        entry = devices.get(device)
        info = logs.get(device)
        head = "  …%s" % short(device)
        if entry:
            head += " %s, aktiv %s" % (entry.get("platform"), entry.get("active"))
            if entry.get("replaces"):
                head += ", ersetzt …%s" % short(str(entry["replaces"]))
        else:
            head += " ohne Geräteeintrag"
        if info and info["lines"]:
            head += "; %d Zeilen in %d Dateien (Nummer %s bis %s), letzte %s" % (
                info["lines"], info["files"], info["first"], info["last"], utc(info["latest"]))
        else:
            head += "; keine Logzeilen"
        if device in states:
            size, mtime = states[device]
            head += "; verdichteter Stand, Datei geändert %s (%d Bytes)" % (utc(mtime * 1000), size)
        print(head)
        if entry is None and info and info["lines"]:
            report.hint("Gerät …%s hat Logs, aber keinen Geräteeintrag." % short(device))
    for device in sorted(set(states) - set(ids)):
        report.hint("Verdichteter Stand ohne Gerät: %s" % device)

    total = sum(info["lines"] for info in logs.values())
    digest = hashlib.sha256()
    for rel, sha in sorted(files):
        digest.update(("%s %s\n" % (rel, sha)).encode())
    for text in report.hints:
        print("Hinweis: %s" % text)
    for text in report.findings:
        print("Befund: %s" % text)
    print("Prüfsumme Logs: %s (%d Zeilen in %d Dateien)" % (digest.hexdigest()[:16], total, len(files)))
    if report.findings:
        print("Ergebnis: %d Befunde." % len(report.findings))
        return 1
    print("Ergebnis: keine Befunde.")
    return 0


def cmd_format(library, version):
    path = library / COMPANION / "library.json"
    if not path.is_file():
        die("%s fehlt." % path)
    value, count = first_line_json(path)
    if value is None or count != 1:
        die("%s ist nicht genau eine lesbare Zeile, nichts geändert." % path)
    old = value.get("v")
    value["v"] = version
    temp = path.with_name(".library.json.praxistest-%d" % os.getpid())
    temp.write_text(json.dumps(value, separators=(",", ":"), ensure_ascii=False) + "\n", encoding="utf-8")
    os.replace(temp, path)
    print("library.json: Format %s statt %s, Kennung %s unverändert." % (version, old, value.get("id")))
    return 0


# ---------------------------------------------------------------------------
# Selbsttest.


def check_pdf(path, pages):
    data = path.read_bytes()
    assert data.startswith(b"%PDF-1.4"), path
    xref = int(data.rsplit(b"startxref\n", 1)[1].split(b"\n", 1)[0])
    assert data[xref:].startswith(b"xref\n"), path
    entries = data[xref:].split(b"\n")[3:]
    for number, entry in enumerate(entries, start=1):
        if not entry.endswith(b" n "):
            break
        offset = int(entry[:10])
        assert data[offset:].startswith(b"%d 0 obj" % number), (path, number)
    assert data.count(b"/Type /Page ") == pages, path


def run(args):
    """Ruft das Skript auf und gibt Exit und Ausgabe zurück."""
    import subprocess

    done = subprocess.run([sys.executable, __file__] + args, capture_output=True, text=True)
    return done.returncode, done.stdout + done.stderr


def cmd_selbsttest():
    with tempfile.TemporaryDirectory() as temp:
        library = Path(temp) / "Praxistest Annotate"
        assert run(["testdaten", str(library)])[0] == 0
        assert run(["testdaten", str(library)])[0] == 1  # nicht leer
        check_pdf(library / "Skript Statistik.pdf", 5)
        second = material_of(library) / "Fassung 2" / "Skript Statistik.pdf"
        check_pdf(second, 6)
        assert (library / "Kapitel 2" / "Skript Wahrscheinlichkeit.pdf").is_file()
        assert (material_of(library) / "praxistest.py").is_file()
        assert ("<%s>" % STATISTIK_ID).encode() in second.read_bytes()
        assert MERKSATZ_B.encode("cp1252") not in second.read_bytes()

        code, out = run(["pruefen", str(library)])
        assert code == 0 and "Noch kein Begleitordner" in out, out

        device_a = "01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8e"
        device_b = "01937b00-4a5e-7b1c-8d2e-3f4a5b6c7d8f"
        comp = library / COMPANION
        (comp / "devices").mkdir(parents=True)
        (comp / "library.json").write_text('{"v":1,"id":"01937b00-0000-7000-8000-00000000000a"}\n')
        (comp / "LIESMICH.txt").write_text("Begleitdaten\n")
        for device in (device_a, device_b):
            (comp / "devices" / (device + ".json")).write_text(
                '{"v":1,"platform":"macos","format":1,"active":"2026-11-30"}\n')
            (comp / "log" / device).mkdir(parents=True)
        (comp / "devices" / ".tmp-replace").write_text("x")

        def line(device, seq, ms):
            return json.dumps({"v": 1, "seq": seq, "op": "put", "t": "annotation", "id": "x",
                               "hlc": [ms, 0, device], "crc": "0"}) + "\n"

        log_a = comp / "log" / device_a / "2026-11.jsonl"
        log_a.write_text(line(device_a, 1, 1795180100000) + line(device_a, 2, 1795180200000))
        (comp / "log" / device_a / "2026-12.jsonl").write_text(line(device_a, 3, 1795180300000))
        (comp / "log" / device_b / "2026-11.jsonl").write_text(line(device_b, 1, 1795180100000))
        code, out = run(["pruefen", str(library)])
        assert code == 0 and "keine Befunde" in out and "Geräte: 2" in out, out
        digest = re.search(r"Prüfsumme Logs: (\w+)", out).group(1)
        expected = hashlib.sha256()
        for rel in sorted(["log/%s/2026-11.jsonl" % device_a, "log/%s/2026-12.jsonl" % device_a,
                           "log/%s/2026-11.jsonl" % device_b]):
            expected.update(("%s %s\n" % (rel, hashlib.sha256((comp / rel).read_bytes()).hexdigest())).encode())
        assert digest == expected.hexdigest()[:16], out
        assert str(Path(temp)) not in out, out

        def fails(text):
            code, out = run(["pruefen", str(library)])
            assert code == 1 and text in out, (text, out)

        dec_a = comp / "log" / device_a / "2026-12.jsonl"
        dec_a.write_text(line(device_a, 3, 1795180200000))
        fails("dieselbe Zeit")
        dec_a.write_text(line(device_a, 2, 1795180300000))
        fails("doppelte oder fallende Nummer (2 nach 2)")
        dec_a.write_text(line(device_a, 3, 1795180300000))
        (comp / "devices" / "fremd.txt").write_text("x")
        fails("Unerwartete Datei in devices/")
        (comp / "devices" / "fremd.txt").unlink()
        (comp / "devices" / (device_b + ".json")).write_text("kaputt\n")
        fails("ist nicht lesbar")
        (comp / "devices" / (device_b + ".json")).write_text(
            '{"v":1,"platform":"macos","format":1,"active":"2026-11-30"}\n')
        (comp / "log" / "fremd").mkdir()
        fails("Unerwarteter Eintrag in log/")
        (comp / "log" / "fremd").rmdir()
        (comp / "log" / device_a / "notiz.txt").write_text("x")
        fails("Unerwartete Datei: log/")
        (comp / "log" / device_a / "notiz.txt").unlink()
        (comp / "LIESMICH.txt").unlink()
        fails("LIESMICH.txt fehlt")
        (comp / "LIESMICH.txt").write_text("Begleitdaten\n")
        library_file = comp / "library.json"
        library_file.write_text('{"v":1,"id":"01937b00-0000-7000-8000-00000000000a"}\n{"v":1,"id":"x"}\n')
        fails("2 Zeilen statt einer")
        assert run(["format", str(library), "2"])[0] == 1
        library_file.write_text("kaputt\n")
        fails("keine Kennung")
        library_file.write_text('{"v":1,"id":"01937b00-0000-7000-8000-00000000000a"}\n')
        assert run(["pruefen", str(library)])[0] == 0

        (comp / "library (conflicted copy 2026-11-30 101112).json").write_text(
            '{"v":1,"id":"01937b00-0000-7000-8000-00000000000b"}\n')
        code, out = run(["pruefen", str(library)])
        assert code == 0 and "Hinweis: Konfliktkopie von library.json" in out, out
        assert digest in out, out  # Konfliktkopien zählen nicht zur Prüfsumme

        (comp / "log" / device_b / "2026-12.jsonl").write_text(line(device_b, 3, 1795180300000))
        code, out = run(["pruefen", str(library)])
        assert code == 1 and "Lücke (3 nach 1)" in out, out
        (comp / "log" / device_b / "2026-12.jsonl").write_text(line(device_a, 2, 1795180300000))
        code, out = run(["pruefen", str(library)])
        assert code == 1 and "eines anderen Geräts" in out, out
        (comp / "log" / device_b / "2026-12.jsonl").unlink()
        (comp / "log" / device_b / "2026-11 (conflicted copy).jsonl").write_text("")
        code, out = run(["pruefen", str(library)])
        assert code == 1 and "Konfliktkopie eines Logs" in out, out
        (comp / "log" / device_b / "2026-11 (conflicted copy).jsonl").unlink()
        log_a.write_text(log_a.read_text() + '{"v":1,"seq":3')
        code, out = run(["pruefen", str(library)])
        assert code == 0 and "ohne Zeilenende" in out, out
        log_a.write_text(log_a.read_text() + "\n" + line(device_a, 3, 1795180250000))
        (comp / "log" / device_a / "2026-12.jsonl").write_text(line(device_a, 4, 1795180300000))
        code, out = run(["pruefen", str(library)])
        assert code == 0 and "keine gültige Logzeile" in out, out
        log_a.write_text(log_a.read_text() + line(device_a, 5, 1795180260000))
        code, out = run(["pruefen", str(library)])
        assert code == 1 and "Lücke (5 nach 3)" in out, out
        log_a.write_text(line(device_a, 1, 1795180100000) + line(device_a, 2, 1795180200000))
        (comp / "log" / device_a / "2026-12.jsonl").write_text(line(device_a, 3, 1795180300000))
        (comp / "log" / device_b / "2026-11.jsonl").write_text(line(device_b, 2, 1795180100000))
        code, out = run(["pruefen", str(library)])
        assert code == 1 and "Anfang fehlt" in out, out
        (comp / "log" / device_b / "2026-11.jsonl").write_text(line(device_b, 1, 1795180100000))
        assert run(["pruefen", str(library)])[0] == 0
        try:
            from compression import zstd
        except ImportError:
            zstd = None
        if zstd is not None:
            (comp / "state").mkdir()
            state = comp / "state" / (device_a + ".jsonl.zst")
            state.write_bytes(zstd.compress(json.dumps(
                {"v": 1, "library": "01937b00-0000-7000-8000-00000000000b", "device": device_a}).encode() + b"\n"))
            code, out = run(["pruefen", str(library)])
            assert code == 0 and "gehört zur Bibliothek" in out, out
            state.write_bytes(zstd.compress(json.dumps(
                {"v": 1, "library": "01937b00-0000-7000-8000-00000000000a", "device": device_b}).encode() + b"\n"))
            fails("nennt im Kopf das Gerät")
            state.write_bytes(zstd.compress(json.dumps(
                {"v": 1, "library": "01937b00-0000-7000-8000-00000000000a", "device": device_a}).encode() + b"\n"))
            assert run(["pruefen", str(library)])[0] == 0
            state.write_bytes(b"kaputt")
            assert run(["pruefen", str(library)])[0] == 1

        assert run(["format", str(library), "2"])[0] == 0
        value, count = first_line_json(comp / "library.json")
        assert value == {"v": 2, "id": "01937b00-0000-7000-8000-00000000000a"} and count == 1
        assert run(["format", str(library), "1"])[0] == 0
        assert run(["format", str(library), "0"])[0] == 2
    print("Selbsttest bestanden.")
    return 0


def die(text, code=1):
    print("praxistest.py: %s" % text, file=sys.stderr)
    sys.exit(code)


def main(argv):
    if len(argv) == 2 and argv[0] == "testdaten":
        cmd_testdaten(Path(argv[1]).expanduser())
        return 0
    if len(argv) == 2 and argv[0] == "pruefen":
        return cmd_pruefen(Path(argv[1]).expanduser())
    if len(argv) == 3 and argv[0] == "format":
        if not argv[2].isdigit() or int(argv[2]) < 1:
            die("Formatversion muss eine ganze Zahl ab 1 sein.", 2)
        return cmd_format(Path(argv[1]).expanduser(), int(argv[2]))
    if argv == ["selbsttest"]:
        return cmd_selbsttest()
    print(__doc__.strip(), file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
