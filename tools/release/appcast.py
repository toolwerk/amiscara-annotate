#!/usr/bin/env python3
"""Update-Feed der Mac-App für Sparkle (docs/release.md), mit genau einer Version.

  appcast.py write <ziel.xml> --version … --build … --minimum-system … --url … --zip …
                   --signature … --notes … --feed …
  appcast.py check <feed.xml> --version … --build … --url … --zip …
                   Exit 1, wenn der Feed nicht zu dieser Version und diesem Zip gehört
                   oder nicht signiert ist
  appcast.py build <feed.xml>
                   gibt die Build-Nummer aus

Nur Standardbibliothek, ab Python 3.9.
"""

import argparse
import re
import sys
from email.utils import formatdate
from pathlib import Path
from xml.etree import ElementTree as ET

SPARKLE = "http://www.andymatuschak.org/xml-namespaces/sparkle"
# Block, den Sparkles sign_update an einen Feed anhängt (#357). Die Signatur selbst prüft
# sign_update --verify mit dem Schlüssel, hier nur Form und Länge.
SIGNATURES = b"<!-- sparkle-signatures:\n"
ET.register_namespace("sparkle", SPARKLE)


class Failure(Exception):
    """Fehler mit einer Meldung für den Menschen."""


def tag(name):
    return f"{{{SPARKLE}}}{name}"


def write(options):
    notes = Path(options.notes).read_text(encoding="utf-8").strip()
    if not notes:
        raise Failure(f"{options.notes} ist leer.")
    rss = ET.Element("rss", {"version": "2.0"})
    channel = ET.SubElement(rss, "channel")
    ET.SubElement(channel, "title").text = "Amiscara Annotate"
    ET.SubElement(channel, "link").text = options.feed
    ET.SubElement(channel, "description").text = "Versionen der Mac-App"
    ET.SubElement(channel, "language").text = "de"
    item = ET.SubElement(channel, "item")
    ET.SubElement(item, "title").text = f"Version {options.version}"
    ET.SubElement(item, "pubDate").text = formatdate(usegmt=True)
    ET.SubElement(item, tag("version")).text = options.build
    ET.SubElement(item, tag("shortVersionString")).text = options.version
    ET.SubElement(item, tag("minimumSystemVersion")).text = options.minimum_system
    ET.SubElement(item, "description", {tag("format"): "markdown"}).text = notes
    ET.SubElement(
        item,
        "enclosure",
        {
            "url": options.url,
            "length": str(Path(options.zip).stat().st_size),
            "type": "application/octet-stream",
            tag("edSignature"): options.signature,
        },
    )
    ET.ElementTree(rss).write(options.target, encoding="utf-8", xml_declaration=True)


def only_item(path):
    items = ET.parse(path).getroot().findall("channel/item")
    if len(items) != 1:
        raise Failure(f"{path}: {len(items)} Versionen statt einer.")
    return items[0]


def build(path):
    value = only_item(path).findtext(tag("version")) or ""
    if not value.isdecimal():
        raise Failure(f"{path}: keine Build-Nummer.")
    return value


def check(options):
    item = only_item(options.target)
    enclosure = item.find("enclosure")
    found = enclosure.attrib if enclosure is not None else {}
    for name, have, want in (
        ("Version", item.findtext(tag("shortVersionString")), options.version),
        ("Build", item.findtext(tag("version")), options.build),
        ("Adresse", found.get("url"), options.url),
        ("Länge", found.get("length"), str(Path(options.zip).stat().st_size)),
    ):
        if have != want:
            raise Failure(f"{options.target}: {name} ist {have}, erwartet {want}.")
    if not found.get(tag("edSignature")):
        raise Failure(f"{options.target}: ohne Signatur.")
    signed_feed(options.target)


def signed_feed(path):
    """Bricht ab, wenn der Feed keinen vollständigen Signaturblock trägt (SURequireSignedFeed)."""
    data = Path(path).read_bytes()
    start = data.rfind(SIGNATURES)
    if start < 0:
        raise Failure(f"{path}: Feed ohne Signatur, die App nähme ihn nicht an.")
    end = data.find(b"-->", start)
    fields = {}
    for line in data[start + len(SIGNATURES) : max(end, start)].decode("utf-8", "replace").splitlines():
        name, _, value = line.partition(":")
        fields[name.strip()] = value.strip()
    if (
        end < 0
        or data[end + 3 :].strip()
        or not re.fullmatch(r"[A-Za-z0-9+/]{86}==", fields.get("edSignature", ""))
        or fields.get("length") != str(start)
    ):
        raise Failure(f"{path}: Signatur des Feeds unvollständig oder für einen anderen Inhalt.")


def main(arguments):
    parser = argparse.ArgumentParser(description="Update-Feed der Mac-App")
    commands = parser.add_subparsers(dest="command", required=True)
    shared = ("version", "build", "url", "zip")
    for command, names in (
        ("write", shared + ("minimum-system", "signature", "notes", "feed")),
        ("check", shared),
        ("build", ()),
    ):
        sub = commands.add_parser(command)
        sub.add_argument("target")
        for name in names:
            sub.add_argument(f"--{name}", required=True)
    options = parser.parse_args(arguments)
    try:
        if options.command == "write":
            write(options)
        elif options.command == "check":
            check(options)
        else:
            print(build(options.target))
    except (Failure, OSError, ET.ParseError) as error:
        print(f"appcast: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
