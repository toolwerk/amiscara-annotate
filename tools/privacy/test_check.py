#!/usr/bin/env python3
"""Tests für check.py mit erfundenen Bundles und Symbollisten."""

import plistlib
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import check  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
DEFAULTS = {"_OBJC_CLASS_$_NSUserDefaults"}


def manifest(tracking=False, collected=(), **reasons):
    return {
        "NSPrivacyTracking": tracking,
        "NSPrivacyTrackingDomains": [],
        "NSPrivacyCollectedDataTypes": list(collected),
        "NSPrivacyAccessedAPITypes": [
            {"NSPrivacyAccessedAPIType": check.PREFIX + name, "NSPrivacyAccessedAPITypeReasons": codes}
            for name, codes in reasons.items()
        ],
    }


class Bundle(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.app = Path(folder.name) / "Test.app"
        self.app.mkdir()
        self.binaries = {}

    def add(self, path, symbols=(), selectors=()):
        file = self.app / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(b"")
        self.binaries[file] = (set(symbols), set(selectors))

    def declare(self, folder, data):
        (self.app / folder).mkdir(parents=True, exist_ok=True)
        (self.app / folder / "PrivacyInfo.xcprivacy").write_bytes(plistlib.dumps(data))

    def check(self):
        return check.check(self.app, self.binaries.__getitem__, self.binaries.__contains__)

    def test_declared_calls_pass(self):
        self.add("app", DEFAULTS)
        self.declare(".", manifest(UserDefaults=["CA92.1"]))
        self.assertEqual(self.check(), ([], []))

    def test_missing_category_names_file_and_call(self):
        self.add("app", DEFAULTS)
        self.declare(".", manifest())
        errors, _ = self.check()
        self.assertEqual(len(errors), 1)
        for part in ("app", "NSUserDefaults", "UserDefaults fehlt"):
            self.assertIn(part, errors[0])

    def test_app_without_manifest_fails(self):
        self.add("app")
        self.assertIn("ohne PrivacyInfo", self.check()[0][0])

    def test_app_manifest_does_not_cover_a_framework(self):
        self.add("app", {"_stat"})
        self.declare(".", manifest(FileTimestamp=["C617.1"]))
        self.add("Frameworks/pdfium.framework/pdfium", {"_stat"})
        errors, _ = self.check()
        self.assertEqual(len(errors), 1)
        self.assertTrue(errors[0].startswith("pdfium.framework: FileTimestamp"), errors[0])
        self.declare("Frameworks/pdfium.framework", manifest(FileTimestamp=["C617.1"]))
        self.assertEqual(self.check(), ([], []))

    def test_invalid_reason_category_and_tracking_fail(self):
        self.add("app", DEFAULTS)
        for data, message in (
            (manifest(UserDefaults=["C617.1"]), "kein gültiger Grund"),
            (manifest(UserDefaults=[]), "kein gültiger Grund"),
            (manifest(UserDefaults=["CA92.1"], Falsch=["CA92.1"]), "unbekannte Kategorie"),
            (manifest(tracking=True, UserDefaults=["CA92.1"]), "Tracking"),
            (manifest(collected=[{}], UserDefaults=["CA92.1"]), "nicht leer"),
        ):
            self.declare(".", data)
            errors, _ = self.check()
            self.assertEqual(len(errors), 1, errors)
            self.assertIn(message, errors[0])

    def test_unused_category_is_only_a_note(self):
        self.add("app")
        self.declare(".", manifest(DiskSpace=["E174.1"]))
        errors, notes = self.check()
        self.assertEqual(errors, [])
        self.assertIn("DiskSpace", notes[0])

    def test_sparkle_needs_no_manifest_on_the_mac_only(self):
        self.add("Contents/MacOS/app")
        self.declare("Contents/Resources", manifest())
        for path in ("Sparkle", "Updater.app/Contents/MacOS/Updater"):
            self.add(f"Contents/Frameworks/Sparkle.framework/Versions/B/{path}", DEFAULTS)
        self.assertEqual(self.check(), ([], []))
        self.add("Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle", (), {"activeInputModes"})
        self.assertIn("ActiveKeyboards fehlt", self.check()[0][0])

    def test_sparkle_in_the_ipad_app_fails(self):
        self.add("app")
        self.declare(".", manifest())
        self.add("Frameworks/Sparkle.framework/Sparkle", DEFAULTS)
        self.assertIn("Sparkle.framework: UserDefaults fehlt", self.check()[0][0])

    def test_boot_time_is_allowed_on_the_mac_only(self):
        self.add("app", (), {"systemUptime"})
        self.declare(".", manifest())
        self.assertIn("SystemBootTime fehlt", self.check()[0][0])

    def test_empty_bundle_fails(self):
        self.assertIn("keine Programme", self.check()[0][0])


class Symbols(unittest.TestCase):
    def found(self, *names):
        return set(check.categories(names, ()))

    def test_variants(self):
        self.assertEqual(self.found("_stat$INODE64", "_fstatat"), {"FileTimestamp"})
        self.assertEqual(self.found("_fstatfs", "_NSURLVolumeAvailableCapacityKey"), {"DiskSpace"})
        self.assertEqual(
            self.found("_$s10Foundation17URLResourceValuesV23contentModificationDateAA0F0VSgvg"), {"FileTimestamp"}
        )
        self.assertEqual(self.found("_getattrlist"), {("FileTimestamp", "DiskSpace")})

    def test_similar_names_do_not_count(self):
        self.assertEqual(self.found("_statistics", "_my_stat", "_OBJC_CLASS_$_NSDate", "_NSURLFileSizeKey"), set())


class OwnManifests(unittest.TestCase):
    def test_are_valid(self):
        for folder, names in (
            ("apps/AmiscaraAnnotate/AmiscaraAnnotate", {"FileTimestamp", "UserDefaults", "DiskSpace"}),
            ("third_party/pdfium", {"FileTimestamp"}),
        ):
            declared, errors = check.read_manifest(ROOT / folder)
            self.assertEqual(errors, [])
            self.assertEqual(set(declared), names)


if __name__ == "__main__":
    unittest.main()
