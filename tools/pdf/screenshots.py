#!/usr/bin/env python3
"""Erzeugt aus docs/mockups/index.html je Ansicht ein PNG.

Nutzt Google Chrome im Headless-Modus und den Druckmodus der Mockup-Seite
(`?print#<id>`), der Inhaltsverzeichnis, Kopftext und Datennotiz ausblendet.
Danach wird der leere Rand unten abgeschnitten.

Aufruf: python3 tools/pdf/screenshots.py [ausgabeordner]
"""
import pathlib
import re
import subprocess
import sys
import tempfile

from PIL import Image, ImageChops

ROOT = pathlib.Path(__file__).resolve().parents[2]
MOCKUP = ROOT / "docs" / "mockups" / "index.html"
OUT = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "tools" / "pdf" / "build" / "img"
CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
WIDTH, HEIGHT = 1440, 2600
BG = (230, 232, 235)  # Hintergrund des Druckmodus der Mockups (#E6E8EB)


def screen_ids():
    html = MOCKUP.read_text(encoding="utf-8")
    return re.findall(r'<section class="screen" id="([^"]+)" data-title="([^"]+)"', html)


def trim(path):
    img = Image.open(path).convert("RGB")
    diff = ImageChops.difference(img, Image.new("RGB", img.size, BG))
    box = diff.getbbox()
    if box:
        left, top, right, bottom = box
        img = img.crop((0, max(0, top - 16), img.width, min(img.height, bottom + 16)))
    img.save(path, optimize=True)
    return img.size


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as profile:
        for sid, title in screen_ids():
            target = OUT / f"{sid}.png"
            url = f"{MOCKUP.as_uri()}?print#{sid}"
            subprocess.run([
                CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars",
                f"--user-data-dir={profile}", "--virtual-time-budget=3000",
                f"--window-size={WIDTH},{HEIGHT}", f"--screenshot={target}", url,
            ], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            w, h = trim(target)
            print(f"{sid:20} {w}x{h}  {title}")


if __name__ == "__main__":
    main()
