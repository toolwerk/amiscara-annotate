#!/usr/bin/env python3
"""Mehrlatenz aus einer Zeitlupenmessung (docs/spikes/stift.md).

Je Zeile ein Einzelbild: `abstand` ist der Weg von der Stiftspitze bis zum Ende
des gezeichneten Strichs, `schritt` der Weg der Spitze seit dem vorigen Bild,
beides in Rastereinheiten (10 pt). Latenz in ms = abstand / schritt * 1000 / fps.

Modi: `rein` (reine Zeichenfläche der Versuchs-App), `app` (Freihand der App über
den Kacheln, #29) und `kacheln` (früherer Modus der Versuchs-App, nur noch lesbar).
Die Mehrlatenz ist der Median von `app` minus dem von `rein`, ohne `app` der von
`kacheln`.
"""

import argparse
import csv
import statistics
import sys
from pathlib import Path

MODES = ("rein", "app", "kacheln")
MIN_ROWS = 5


def read(path, fps):
    values = {mode: [] for mode in MODES}
    with path.open(newline="", encoding="utf-8-sig") as handle:
        reader = csv.DictReader(handle)
        missing = {"modus", "bild", "abstand", "schritt"} - set(reader.fieldnames or [])
        if missing:
            raise ValueError(f"Spalten fehlen: {', '.join(sorted(missing))}")
        for row in reader:
            number = reader.line_num
            if any((extra or "").strip() for extra in row.get(None) or []):
                # Ein Komma als Dezimalzeichen ohne Anführungszeichen zerlegt die Zeile.
                print(
                    f"Zeile {number}: zu viele Felder (Komma als Dezimalzeichen? Punkt verwenden), übersprungen",
                    file=sys.stderr,
                )
                continue
            mode = (row.get("modus") or "").strip().lower()
            if mode not in values:
                print(f"Zeile {number}: unbekannter Modus {mode!r}, übersprungen", file=sys.stderr)
                continue
            try:
                distance = float((row.get("abstand") or "").replace(",", "."))
                step = float((row.get("schritt") or "").replace(",", "."))
            except ValueError:
                print(f"Zeile {number}: keine Zahl, übersprungen", file=sys.stderr)
                continue
            if step <= 0 or distance < 0:
                print(f"Zeile {number}: schritt <= 0 oder abstand < 0, übersprungen", file=sys.stderr)
                continue
            values[mode].append(distance / step * 1000 / fps)
    return values


def main():
    default = Path(__file__).resolve().parent.parent / "messung.csv"
    parser = argparse.ArgumentParser(description="Mehrlatenz der Freihand der App aus messung.csv")
    parser.add_argument("datei", nargs="?", type=Path, default=default)
    parser.add_argument("--fps", type=float, default=240, help="Bilder je Sekunde der Zeitlupe")
    args = parser.parse_args()
    if args.fps <= 0:
        parser.error("--fps muss größer als 0 sein")
    if not args.datei.is_file():
        print(f"Datei fehlt: {args.datei}", file=sys.stderr)
        return 1
    try:
        values = read(args.datei, args.fps)
    except ValueError as error:
        print(error, file=sys.stderr)
        return 1

    medians = {}
    for mode in MODES:
        latencies = values[mode]
        if not latencies:
            if mode != "kacheln":
                print(f"{mode}: keine Werte")
            continue
        medians[mode] = statistics.median(latencies)
        print(
            f"{mode}: n={len(latencies)}, Median {medians[mode]:.1f} ms, "
            f"Mittel {statistics.fmean(latencies):.1f} ms"
        )
        if len(latencies) < MIN_ROWS:
            print(f"Warnung: {mode} hat weniger als {MIN_ROWS} Werte", file=sys.stderr)
    compared = "app" if "app" in medians else "kacheln"
    if "rein" in medians and compared in medians:
        print(f"Mehrlatenz (Median {compared} - rein): {medians[compared] - medians['rein']:.1f} ms")
    else:
        print("Mehrlatenz: offen, es fehlen Werte von rein oder app")
    return 0


if __name__ == "__main__":
    sys.exit(main())
