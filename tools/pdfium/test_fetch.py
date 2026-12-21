#!/usr/bin/env python3
"""Tests für das Laden in scripts/fetch-pdfium.sh, mit einer Attrappe statt curl."""

import hashlib
import os
import platform
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ASSETS = {
    "toolwerk/amiscara-annotate pdfium-test-1": ["mac-univ", "ios-device-arm64", "ios-simulator-arm64"],
    "example/pdfium chromium/1": ["linux-arm64", "linux-x64"],
}
# Schreibt die Adresse ins Log und den Dateinamen als Inhalt, sonst scheitert der Download.
CURL = """#!/bin/sh
while [ $# -gt 1 ]; do [ "$1" = -o ] && out=$2; shift; done
echo "$1" >>"$LOG"
[ -z "$OFFLINE" ] || exit 22
printf %s "${1##*/}" >"$out"
"""


class Fetch(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.repo = self.folder / "repo"
        self.download = self.repo / "vendor/download"
        for path in (self.repo / "scripts", self.repo / "vendor", self.folder / "bin"):
            path.mkdir(parents=True)
        shutil.copy(ROOT / "scripts/fetch-pdfium.sh", self.repo / "scripts")
        # gh darf nicht aufgerufen werden.
        for name, text in (("curl", CURL), ("gh", '#!/bin/sh\necho gh >>"$LOG"\nexit 1\n')):
            (self.folder / "bin" / name).write_text(text)
            (self.folder / "bin" / name).chmod(0o755)

    def fetch(self, wrong_sum=False, **environment):
        lines = ["tag chromium/1", "version 1.0.1.0", f"commit {'a' * 40}"]
        for release, packages in ASSETS.items():
            lines.append(f"release {release}")
            for package in packages:
                name = f"pdfium-{package}.tgz"
                lines.append(f"asset {name} {'0' * 64 if wrong_sum else hashlib.sha256(name.encode()).hexdigest()}")
        (self.repo / "vendor/pdfium.lock").write_text("\n".join(lines) + "\n")
        log = self.folder / "log"
        log.write_text("")
        path = f"{self.folder / 'bin'}:{os.environ['PATH']}"
        done = subprocess.run(
            ["bash", str(self.repo / "scripts/fetch-pdfium.sh")],
            env={**os.environ, "PATH": path, "LOG": str(log), "OFFLINE": "", **environment},
            capture_output=True,
            text=True,
        )
        # Die Attrappen sind keine Archive: Auch ein gelungener Download endet beim Entpacken.
        self.assertNotEqual(done.returncode, 0)
        return done.stderr, log.read_text().split()

    def test_loads_from_the_release_without_gh(self):
        _, urls = self.fetch()
        # Der Mac lädt alle Pakete, Linux nur das der eigenen Architektur.
        own = "linux-x64" if platform.machine() == "x86_64" else "linux-arm64"
        wanted = {
            f"https://github.com/{repo}/releases/download/{tag.replace('/', '%2F')}/pdfium-{package}.tgz"
            for (repo, tag), packages in ((release.split(), names) for release, names in ASSETS.items())
            for package in packages
            if platform.system() == "Darwin" or package == own
        }
        self.assertEqual(sorted(urls), sorted(wanted))
        self.assertEqual({path.name for path in self.download.iterdir()}, {url.rsplit("/", 1)[1] for url in urls})
        # Vorhandene, passende Dateien lädt es nicht noch einmal.
        self.assertEqual(self.fetch()[1], [])

    def test_wrong_sum_stops_and_keeps_nothing(self):
        error, urls = self.fetch(wrong_sum=True)
        self.assertIn("Prüfsumme falsch", error)
        self.assertEqual(len(urls), 1)
        self.assertEqual(list(self.download.iterdir()), [])

    def test_failed_download_stops_and_keeps_nothing(self):
        error, _ = self.fetch(OFFLINE="1")
        self.assertIn("Download fehlgeschlagen", error)
        self.assertEqual(list(self.download.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
