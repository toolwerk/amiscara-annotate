#!/usr/bin/env python3
"""Baut die Lizenzliste der App (licenses.json) aus der Ausgabe von cargo about, den
Lizenztexten von PDFium, den hinterlegten Texten in third_party/rust und denen der
Swift-Pakete in third_party/swift.

Aufruf über scripts/licenses.sh: build.py <cargo-about.json> <ziel.json>
Nur Standardbibliothek, ab Python 3.9.
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUST = ROOT / "third_party/rust"
PDFIUM = ROOT / "third_party/pdfium"
# Lizenzen, deren Text für alle gleich ist und keinen Rechteinhaber nennt: Hier darf der
# Mustertext von cargo about stehen bleiben.
GENERIC = {"MPL-2.0"}
# Platzhalter eines Mustertextes, der nie in der App landen darf. `<year>` allein steht zu
# Recht im Text von FreeType.
PLACEHOLDERS = ("<year> <", "<owner>", "<copyright holder")


class Failure(Exception):
    """Fehler mit einer Meldung für den Menschen."""


def read(path):
    data = path.read_bytes()
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return data.decode("latin-1")


def clean(text):
    lines = [line.rstrip() for line in text.lstrip("\ufeff").splitlines()]
    return "\n".join(lines).strip("\n")


class Listing:
    """Komponenten mit Verweisen auf Texte, die jeder nur einmal drinstehen."""

    def __init__(self):
        self.components = []

    def add(self, group, name, version, licenses, url, texts):
        texts = list(dict.fromkeys(clean(text) for text in texts))
        if not texts or not all(texts):
            raise Failure(f"{name}: leerer Lizenztext.")
        for text in texts:
            found = [mark for mark in PLACEHOLDERS if mark in text]
            if found:
                raise Failure(f"{name}: Mustertext mit {found[0]} statt des echten Lizenztextes.")
        self.components.append(
            {
                "name": name,
                "version": version,
                "group": group,
                "licenses": licenses,
                "url": url,
                "texts": texts,
            }
        )

    def output(self):
        order = ["pdfium", "rust", "std", "swift"]
        # PDFium und Rust selbst stehen am Anfang ihrer Gruppe.
        first = {"PDFium", "Rust"}
        self.components.sort(
            key=lambda c: (order.index(c["group"]), c["name"] not in first, c["name"].lower(), c["version"] or "")
        )
        numbers = {}
        for component in self.components:
            component["texts"] = [numbers.setdefault(text, len(numbers)) for text in component["texts"]]
        return {"components": self.components, "texts": list(numbers)}


def package_extras(folder, licenses):
    """Texte im Paket, die cargo about nicht nennt: Rechteinhaber in COPYRIGHT und COPYING,
    NOTICE bei Apache-2.0 (Abschnitt 4d) und die Lizenz mitgelieferter Unicode-Tabellen."""
    extras = sorted(
        path for path in folder.iterdir() if path.is_file() and re.match(r"(COPYRIGHT|COPYING)(\.|$)", path.name)
    )
    if "Apache-2.0" in licenses:
        extras += sorted(path for path in folder.glob("NOTICE*") if path.is_file())
    extras += sorted(folder.glob("**/LICENSE-UNICODE"))
    return [read(path) for path in extras]


def add_rust(listing, about, index):
    stored = dict(index["crates"])
    unused = set(stored)
    crates = {}
    for entry in about["licenses"]:
        for user in entry["used_by"]:
            package = user["crate"]
            crate = crates.setdefault(package["id"], {"package": package, "licenses": [], "texts": []})
            if entry["id"] not in crate["licenses"]:
                crate["licenses"].append(entry["id"])
            text = entry["text"]
            if entry["source_path"] is None and entry["id"] not in GENERIC:
                name = package["name"]
                if name not in stored:
                    raise Failure(
                        f"{name} {package['version']}: kein Lizenztext im Paket ({entry['id']}). "
                        "Text in third_party/rust/crates/ hinterlegen und in third_party/rust/index.json "
                        "eintragen (third_party/rust/README.md); passt die Prüfsumme in about.toml nicht "
                        "mehr, dort nachziehen."
                    )
                unused.discard(name)
                text = read(RUST / stored[name])
            elif entry["source_path"] and entry["source_path"].endswith(".rs"):
                # Kopf einer Quelldatei: ohne die Kommentarzeichen, der Code danach entfällt.
                head = re.match(r"(?:[ \t]*//.*\n?)+", text.lstrip())
                if head:
                    text = re.sub(r"(?m)^[ \t]*//[/!]? ?", "", head.group(0))
            crate["texts"].append(text)
    if unused:
        raise Failure(f"third_party/rust/index.json: nicht mehr nötig: {', '.join(sorted(unused))}. Eintrag entfernen.")
    missing = {entry["package"]["name"] for entry in about["crates"]} - {
        crate["package"]["name"] for crate in crates.values()
    }
    if missing:
        raise Failure(f"ohne Lizenz in der Ausgabe von cargo about: {', '.join(sorted(missing))}.")
    for crate in crates.values():
        package = crate["package"]
        folder = Path(package["manifest_path"]).parent
        listing.add(
            "rust",
            package["name"],
            package["version"],
            sorted(crate["licenses"]),
            f"https://crates.io/crates/{package['name']}/{package['version']}",
            crate["texts"] + package_extras(folder, crate["licenses"]),
        )


def add_std(listing, index):
    for entry in index["std"]:
        listing.add("std", entry["name"], None, entry["licenses"], entry["url"], [read(RUST / entry["file"])])
    named = {entry["file"] for entry in index["std"]} | set(index["crates"].values())
    present = {str(path.relative_to(RUST)) for path in RUST.glob("*/*.txt")}
    if named != present:
        raise Failure(f"third_party/rust: Dateien und index.json passen nicht zusammen: {sorted(named ^ present)}.")


def add_pdfium(listing):
    lock = read(ROOT / "vendor/pdfium.lock")
    version = re.search(r"(?m)^version (\S+)$", lock)
    if not version:
        raise Failure("vendor/pdfium.lock: keine Zeile version.")
    files = sorted((PDFIUM / "licenses").glob("*.txt"))
    if not files:
        raise Failure("third_party/pdfium/licenses ist leer.")
    for path in files:
        if path.stem == "pdfium":
            url = "https://pdfium.googlesource.com/pdfium/"
            listing.add("pdfium", "PDFium", version.group(1), [], url, [read(path)])
        else:
            listing.add("pdfium", path.stem, None, [], None, [read(path)])


def swift_packages(project):
    """Name, Version und Adresse je Eintrag unter `packages:` in project.yml."""
    packages = {}
    inside = False
    name = None
    for line in project.splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not line.startswith(" "):
            inside = re.match(r"packages:\s*(#.*)?$", line) is not None
            if line.startswith("packages:") and not inside:
                raise Failure("project.yml: packages bitte als eingerückten Block schreiben.")
            continue
        if not inside:
            continue
        entry = re.match(r"  ([^\s:#][^:]*):", line)
        if not entry and (name is None or not line.startswith("    ")):
            raise Failure("project.yml: Einträge unter packages bitte mit zwei Leerzeichen einrücken.")
        if entry:
            if not re.match(r"\s*(#.*)?$", line[entry.end():]):
                raise Failure("project.yml: Angaben eines Pakets bitte auf eigene Zeilen schreiben.")
            name = entry.group(1).strip("\"'")
            packages[name] = {}
        field = re.match(r"\s{4,}(url|from|exactVersion|version|majorVersion|minorVersion):\s*[\"']?([^\s\"'#]+)", line)
        if field and name:
            packages[name][field.group(1)] = field.group(2)
    return packages


def add_swift(listing):
    for name, fields in swift_packages(read(ROOT / "apps/AmiscaraAnnotate/project.yml")).items():
        path = ROOT / "third_party/swift" / name / "LICENSE"
        if not path.is_file():
            raise Failure(f"Swift-Paket {name}: third_party/swift/{name}/LICENSE fehlt.")
        version = next((value for key, value in fields.items() if key != "url"), None)
        listing.add("swift", name, version, [], fields.get("url"), [read(path)])


def main(arguments):
    if len(arguments) != 2:
        print(__doc__, file=sys.stderr)
        return 1
    try:
        about = json.loads(Path(arguments[0]).read_text(encoding="utf-8"))
        index = json.loads(read(RUST / "index.json"))
        listing = Listing()
        add_pdfium(listing)
        add_rust(listing, about, index)
        add_std(listing, index)
        add_swift(listing)
        result = json.dumps(listing.output(), ensure_ascii=False, indent=1) + "\n"
        Path(arguments[1]).write_text(result, encoding="utf-8")
    except (Failure, OSError) as error:
        print(f"licenses: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
