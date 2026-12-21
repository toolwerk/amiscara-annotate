#!/usr/bin/env python3
"""Tests für build.py: Abbrüche bei fehlenden Texten und die Swift-Pakete aus project.yml."""

import copy
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import build  # noqa: E402

SPARKLE = 'packages:\n  Sparkle: # Updates\n    url: https://example.org/sparkle\n    from: "2.0.0"\ntargets:\n  App:\n'


class SwiftPackages(unittest.TestCase):
    def test_reads_name_version_and_address(self):
        self.assertEqual(
            build.swift_packages(SPARKLE), {"Sparkle": {"url": "https://example.org/sparkle", "from": "2.0.0"}}
        )

    def test_project_without_packages(self):
        self.assertEqual(build.swift_packages("targets:\n  App:\n    sources: []\n"), {})

    def test_other_spellings_stop_instead_of_being_skipped(self):
        for text in (
            "packages: {Sparkle: {url: a}}\n",
            "packages:\n  Sparkle: {url: a, from: 1.0.0}\n",
            "packages:\n    Sparkle:\n        url: a\n",
        ):
            with self.subTest(text), self.assertRaises(build.Failure):
                build.swift_packages(text)


class Texts(unittest.TestCase):
    def add(self, text):
        build.Listing().add("rust", "a", "1", ["MIT"], None, [text])

    def test_empty_and_template_texts_stop(self):
        for text in ("", " \n", "Copyright (c) <year> <copyright holders>", "Copyright (c) <year> <owner>"):
            with self.subTest(text), self.assertRaises(build.Failure):
                self.add(text)
        # So steht es im Text von FreeType.
        self.add("copyright © <year> The FreeType Project")

    def test_same_text_is_stored_once(self):
        listing = build.Listing()
        listing.add("rust", "b", "1", ["MIT"], None, ["Text  \r\nzwei\n"])
        listing.add("rust", "a", "1", ["MIT"], None, ["\ufeffText\nzwei"])
        output = listing.output()
        self.assertEqual(output["texts"], ["Text\nzwei"])
        self.assertEqual([(c["name"], c["texts"]) for c in output["components"]], [("a", [0]), ("b", [0])])


class RustCrates(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        package = {"id": "x", "name": "x", "version": "1.0.0", "manifest_path": str(self.folder / "Cargo.toml")}
        entry = {"id": "MIT", "text": "Muster", "source_path": None, "used_by": [{"crate": package}]}
        self.about = {"licenses": [entry], "crates": [{"package": package}]}

    def run_rust(self, about, crates):
        listing = build.Listing()
        build.add_rust(listing, about, {"crates": crates})
        return listing.components[0]

    def test_missing_text_needs_a_stored_one(self):
        with self.assertRaisesRegex(build.Failure, "x 1.0.0"):
            self.run_rust(self.about, {})
        stored = self.run_rust(self.about, {"x": "crates/htmlescape.txt"})
        self.assertIn("Viktor Dahl", stored["texts"][0])

    def test_unused_entry_stops(self):
        about = copy.deepcopy(self.about)
        about["licenses"][0]["source_path"] = "LICENSE"
        with self.assertRaisesRegex(build.Failure, "nicht mehr nötig: x"):
            self.run_rust(about, {"x": "crates/htmlescape.txt"})

    def test_crate_without_license_stops(self):
        about = copy.deepcopy(self.about)
        about["licenses"][0]["source_path"] = "LICENSE"
        about["crates"].append({"package": {"name": "y"}})
        with self.assertRaisesRegex(build.Failure, "y"):
            self.run_rust(about, {})

    def test_notice_and_copyright_come_along(self):
        about = copy.deepcopy(self.about)
        about["licenses"][0].update(id="Apache-2.0", source_path="LICENSE", text="Lizenz")
        (self.folder / "NOTICE").write_text("Hinweis")
        (self.folder / "COPYRIGHT").write_text("Inhaber")
        self.assertEqual(self.run_rust(about, {})["texts"], ["Lizenz", "Inhaber", "Hinweis"])


if __name__ == "__main__":
    unittest.main()
