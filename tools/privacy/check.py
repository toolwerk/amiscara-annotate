#!/usr/bin/env python3
"""Prüft die Angaben für Apple (PrivacyInfo.xcprivacy) in einem gebauten App-Bundle.

    python3 tools/privacy/check.py <App-Bundle>

Durchsucht jede Mach-O-Datei nach den Aufrufen, für die Apple einen Grund verlangt, und
vergleicht sie mit dem Manifest des Bundles, in dem die Datei liegt: Das Manifest der App gilt
nicht für ein Framework darin. Fehlt etwas, endet es mit Exit 1 (docs/release.md, Abschnitt
„Store-Formalien“). Listen nach
https://developer.apple.com/documentation/bundleresources/app-privacy-configuration/nsprivacyaccessedapitypes/nsprivacyaccessedapitype
"""

import plistlib
import re
import subprocess
import sys
from pathlib import Path

PREFIX = "NSPrivacyAccessedAPICategory"
# Je Kategorie die Gründe, die Apple zulässt.
REASONS = {
    "FileTimestamp": {"DDA9.1", "C617.1", "3B52.1", "0A2A.1"},
    "SystemBootTime": {"35F9.1", "8FFB.1", "3D61.1"},
    "DiskSpace": {"85F4.1", "E174.1", "7D9E.1", "B728.1"},
    "ActiveKeyboards": {"3EC4.1", "54BD.1"},
    "UserDefaults": {"CA92.1", "1C8F.1", "C56D.1", "AC6B.1"},
}
# Undefinierte Symbole ohne den führenden Unterstrich, immer als ganzer Name.
SYMBOLS = {
    "FileTimestamp": (
        r"stat|fstat|fstatat|lstat|NSFileCreationDate|NSFileModificationDate"
        r"|NSURLContentModificationDateKey|NSURLCreationDateKey"
        r"|\$s10Foundation17URLResourceValuesV\d+(contentModificationDate|creationDate).*"
    ),
    "SystemBootTime": r"mach_absolute_time",
    "DiskSpace": (
        r"statfs|statvfs|fstatfs|fstatvfs|NSFileSystemFreeSize|NSFileSystemSize"
        r"|NSURLVolume(Available|Total)Capacity\w*Key"
        r"|\$s10Foundation17URLResourceValuesV\d+volume(Available|Total)Capacity.*"
    ),
    "UserDefaults": r"OBJC_CLASS_\$_NSUserDefaults|\$s7SwiftUI10AppStorage.*",
}
# Apple führt diese Aufrufe in beiden Kategorien, eine davon genügt.
EITHER = (("FileTimestamp", "DiskSpace"), r"getattrlist|fgetattrlist|getattrlistat|getattrlistbulk")
# Methoden stehen nicht als Symbol in der Datei, sondern als Name in __objc_methname.
SELECTORS = {
    "FileTimestamp": "fileModificationDate",
    "SystemBootTime": "systemUptime",
    "ActiveKeyboards": "activeInputModes",
}
# Apple verlangt die Gründe für iOS, iPadOS, tvOS, visionOS und watchOS, nicht für macOS. Was nur
# in der Mac-App steckt, steht deshalb hier statt in einem Manifest; Neues fällt trotzdem auf.
MAC_ONLY = {
    # Sparkle liefert kein Manifest mit und gehört nicht zur iPad-App.
    "Sparkle.framework": {"FileTimestamp", "SystemBootTime", "DiskSpace", "UserDefaults"},
    # DocumentCanvas.swift misst nur auf dem Mac Zeiten mit systemUptime.
    "": {"SystemBootTime"},
}
MAGIC = {bytes.fromhex(text) for text in ("cffaedfe", "cefaedfe", "cafebabe", "cafebabf")}
BUNDLES = {".app", ".framework", ".xpc", ".appex", ".bundle"}


def categories(symbols, selectors):
    """Kategorien als {Kategorie oder Paar: Aufrufe}, aus den Listen einer Datei."""
    found = {}
    # x86_64 hängt Fassungen an, z. B. stat$INODE64.
    names = [re.sub(r"\$(INODE64|UNIX2003|NOCANCEL)$", "", name.removeprefix("_")) for name in symbols]
    for category, pattern in [*SYMBOLS.items(), EITHER]:
        if hits := {name for name in names if re.fullmatch(pattern, name)}:
            found[category] = hits
    for category, name in SELECTORS.items():
        if name in selectors:
            found.setdefault(category, set()).add(name)
    return found


def read_binary(path):
    """Undefinierte Symbole und Namen der Methoden aller Architekturen einer Mach-O-Datei."""

    def lines(*command):
        done = subprocess.run([*command, str(path)], check=True, capture_output=True, text=True, errors="replace")
        return done.stdout.splitlines()

    symbols = {line.split()[-1] for line in lines("nm", "-u", "-arch", "all") if line.strip()}
    text = lines("otool", "-arch", "all", "-v", "-s", "__TEXT", "__objc_methname")
    return symbols, {line.split()[-1] for line in text if line.strip()}


def is_binary(path):
    if path.is_symlink() or not path.is_file():
        return False
    with open(path, "rb") as file:
        return file.read(4) in MAGIC


def bundle_of(path, app):
    """Innerstes Bundle, in dem die Datei liegt."""
    return next((parent for parent in path.parents if parent.suffix in BUNDLES or parent == app), app)


def read_manifest(bundle):
    """Angegebene Kategorien mit Gründen und die Fehler darin; None ohne Manifest."""
    for folder in ("Contents/Resources", "Resources", "."):
        path = bundle / folder / "PrivacyInfo.xcprivacy"
        if path.is_file():
            break
    else:
        return None, []
    try:
        data = plistlib.loads(path.read_bytes())
    except Exception as error:  # plistlib wirft je nach Schaden sehr verschiedene Fehler
        return {}, [f"{path.name} nicht lesbar: {error}"]
    declared, errors = {}, []
    # Die Datenschutzerklärung und „Keine Daten erfasst“ in App Store Connect sagen dasselbe.
    if data.get("NSPrivacyTracking") is not False or data.get("NSPrivacyTrackingDomains"):
        errors.append("NSPrivacyTracking ist nicht aus")
    if data.get("NSPrivacyCollectedDataTypes") != []:
        errors.append("NSPrivacyCollectedDataTypes ist nicht leer")
    for entry in data.get("NSPrivacyAccessedAPITypes", []):
        category = entry.get("NSPrivacyAccessedAPIType", "").removeprefix(PREFIX)
        reasons = set(entry.get("NSPrivacyAccessedAPITypeReasons", []))
        if category not in REASONS:
            errors.append(f"unbekannte Kategorie {category!r}")
        elif category in declared:
            errors.append(f"{category} doppelt")
        elif not reasons or reasons - REASONS[category]:
            errors.append(f"{category}: kein gültiger Grund {sorted(reasons - REASONS[category])}")
        declared[category] = reasons
    return declared, errors


def check(app, read=read_binary, is_binary=is_binary):
    """Fehler und Hinweise zu einem App-Bundle."""
    mac = (app / "Contents").is_dir()
    used, errors, notes = {app: {}}, [], []
    files = [path for path in sorted(app.rglob("*")) if is_binary(path)]
    if not files:
        return [f"{app}: keine Programme gefunden"], []
    contents = {path: read(path) for path in files}
    # Jede App ruft etwas im System auf: Ohne ein einziges Symbol liest nm die Dateien nicht mehr.
    if not any(symbols for symbols, _ in contents.values()):
        return [f"{app}: nm nennt keine Symbole"], []
    for path, content in contents.items():
        for category, names in categories(*content).items():
            entry = used.setdefault(bundle_of(path, app), {}).setdefault(category, [])
            entry.append(f"{path.relative_to(app)}: {', '.join(sorted(names))}")
    for bundle, found in used.items():
        parts = bundle.relative_to(app).parts
        declared, broken = read_manifest(bundle)
        errors += [f"{bundle.name}: {text}" for text in broken]
        allowed = set(declared or {})
        if mac:
            # Auch die Programme in Sparkle.framework, z. B. Updater.app.
            for part in parts or ("",):
                allowed |= MAC_ONLY.get(part, set())
        for category, where in found.items():
            options = category if isinstance(category, tuple) else (category,)
            if not allowed & set(options):
                errors += [f"{bundle.name}: {' oder '.join(options)} fehlt im Manifest ({text})" for text in where]
        if bundle == app and declared is None:
            errors.append(f"{bundle.name}: ohne PrivacyInfo.xcprivacy")
        needed = {name for category in found for name in (category if isinstance(category, tuple) else (category,))}
        notes += [f"{bundle.name}: {name} angegeben, aber nicht gefunden" for name in sorted(set(declared or {}) - needed)]
    return errors, notes


def main(arguments):
    if len(arguments) != 1 or not Path(arguments[0]).is_dir():
        print("Aufruf: check.py <App-Bundle>", file=sys.stderr)
        return 2
    app = Path(arguments[0]).resolve()
    errors, notes = check(app)
    for text in notes:
        print(f"Hinweis: {text}")
    for text in errors:
        print(f"check.py: {text}", file=sys.stderr)
    if not errors:
        print(f"Angaben für Apple vollständig: {app.name} ({'Mac' if (app / 'Contents').is_dir() else 'iPad'})")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
