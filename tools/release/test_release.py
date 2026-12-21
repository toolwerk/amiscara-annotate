#!/usr/bin/env python3
"""Tests für appcast.py und die Release-Skripte, mit Attrappen statt GitHub und Apple."""

import base64
import hashlib
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from html.parser import HTMLParser
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import appcast  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
KEY = "A" * 43 + "="
SITE = "https://toolwerk.github.io/amiscara-annotate/"
URL = "https://github.com/toolwerk/amiscara-annotate/releases/download/v1.2.3/Amiscara-Annotate-1.2.3-7.zip"

# Eine Attrappe für alle Werkzeuge, die GitHub, Apple oder das Netz ansprechen. Der Zustand
# (Releases mit Dateien) liegt als Ordner in $STATE, jeder ändernde Aufruf steht in $STATE/log,
# die Schritte des Baus in $STATE/build.
STUB = r'''#!/usr/bin/env python3
import base64, hashlib, json, os, plistlib, shutil, subprocess, sys
from pathlib import Path

name, args = Path(sys.argv[0]).name, sys.argv[1:]
state = Path(os.environ["STATE"])
releases = state / "releases"

def log(line):
    with open(state / "log", "a") as file:
        file.write(line + "\n")

# FAIL nennt den Aufruf, der scheitern soll, z. B. "codesign --verify".
if os.environ.get("FAIL") and " ".join([name, *args]).startswith(os.environ["FAIL"]):
    sys.exit(1)
if name == "ditto":
    if "-x" in args:
        (Path(args[-1]) / "Amiscara Annotate.app").mkdir(parents=True)
    else:
        Path(args[-1]).write_bytes(b"app")
elif name == "codesign":
    flags = "0x0(none)" if os.environ.get("NOT_HARDENED") else "0x10000(runtime)"
    if "-dv" in args:
        print(
            f"CodeDirectory v=20500 flags={flags}", "Authority=Developer ID Application: Test (7N2W4T6UPV)",
            "TeamIdentifier=7N2W4T6UPV", "Timestamp=heute", sep="\n", file=sys.stderr,
        )
elif name == "xcrun":
    if args[:2] == ["notarytool", "submit"]:
        print(json.dumps({"id": "1", "status": os.environ.get("NOTARY", "Accepted")}))
    elif args[:2] == ["notarytool", "log"]:
        Path(args[-1]).write_text("Grund")
elif name == "lipo":
    print(os.environ.get("ARCHS", "x86_64 arm64"))
elif name == "file":
    print("Mach-O universal binary: executable")
elif name == "security":
    if "NO_IDENTITY" not in os.environ:
        print('1) 00 "Developer ID Application: Test (7N2W4T6UPV)"')
        print('2) 01 "Apple Distribution: Test (7N2W4T6UPV)"')
elif name == "generate_keys":
    print(os.environ.get("KEYCHAIN_KEY", "A" * 43 + "="))
elif name in ("sign_update", "generate_keys") and args[:2] != ["--account", "amiscara-annotate"]:
    sys.exit(f"{name}: falsches Konto {args}")
elif name == "sign_update" and args[-1].endswith(".xml"):
    # Wie sign_update mit einem Feed: Signaturblock anhängen oder prüfen. Als Signatur dient der
    # SHA-512 des Inhalts, BAD_FEED_SIGNATURE setzt eine falsche. Ohne --disable-signing-warning
    # schriebe das echte Werkzeug den Feed mit einem Warnkommentar neu.
    if "--verify" not in args and "--disable-signing-warning" not in args:
        sys.exit("sign_update: Feed ohne --disable-signing-warning")
    feed = Path(args[-1])
    data = feed.read_bytes()
    mark = b"<!-- sparkle-signatures:\n"
    content = data[: data.rfind(mark)] if mark in data else data
    signature = base64.b64encode(hashlib.sha512(content).digest()).decode()
    if "--verify" in args:
        sys.exit(0 if data.endswith(f"edSignature: {signature}\nlength: {len(content)}\n-->\n".encode()) else 1)
    if os.environ.get("BAD_FEED_SIGNATURE"):
        signature = "C" * 86 + "=="
    feed.write_bytes(content + f"<!-- sparkle-signatures:\nedSignature: {signature}\nlength: {len(content)}\n-->\n".encode())
elif name == "sign_update":
    if "--verify" not in args:
        print(os.environ.get("SIGNATURE", "B" * 86 + "=="))
elif name == "xcodebuild":
    log(f"xcodebuild {args[0]}")
    if args[0] == "-resolvePackageDependencies":
        packages = Path(args[args.index("-derivedDataPath") + 1]) / "SourcePackages"
        subprocess.run(["git", "clone", "-q", os.environ["SPARKLE"], str(packages / "checkouts/Sparkle")], check=True)
        tools = packages / "artifacts/sparkle/Sparkle/bin"
        tools.mkdir(parents=True)
        for tool in ("generate_keys", "sign_update"):
            shutil.copy(sys.argv[0], tools / tool)
    elif args[0] == "archive" and "generic/platform=iOS" in args:
        log("signed" if "CODE_SIGNING_ALLOWED=NO" not in args else "unsigned")
        with open(state / "build", "a") as file:
            file.write("archive " + args[args.index("-configuration") + 1] + "\n")
        # DURING_BUILD ist ein Befehl, der während des Baus den Stand ändert.
        subprocess.run(os.environ.get("DURING_BUILD", "true"), shell=True, check=True)
        app = Path(args[args.index("-archivePath") + 1]) / "Products/Applications/Amiscara Annotate.app"
        framework = app / "Frameworks/pdfium.framework"
        framework.mkdir(parents=True)
        both = {"MinimumOSVersion": "18.0", "CFBundleSupportedPlatforms": ["iPhoneOS"]}
        own = {
            "CFBundleIdentifier": "net.staude.amiscara.annotate", "CFBundleShortVersionString": "1.2.3",
            "CFBundleVersion": "7", "UIDeviceFamily": [2], "ITSAppUsesNonExemptEncryption": False,
        }
        # APP und PDFIUM ändern Werte der Info.plist, null nimmt einen heraus.
        for bundle, values, name in ((app, {**both, **own}, "APP"), (framework, both, "PDFIUM")):
            values = {**values, **json.loads(os.environ.get(name, "{}"))}
            values = {key: value for key, value in values.items() if value is not None}
            (bundle / "Info.plist").write_bytes(plistlib.dumps(values))
            (bundle / "PrivacyInfo.xcprivacy").touch()
        (app / "app").write_text("Programm" + os.environ.get("PATH_IN_LIBRARY", ""))
        # ADD und REMOVE nennen eine Datei oder einen Ordner der App.
        if "ADD" in os.environ:
            (app / os.environ["ADD"]).mkdir()
        if "REMOVE" in os.environ:
            gone = app / os.environ["REMOVE"]
            shutil.rmtree(gone) if gone.is_dir() else gone.unlink()
    elif args[0] == "-exportArchive" and args[args.index("-exportOptionsPlist") + 1].endswith("TestFlight.plist"):
        log("upload " + " ".join(args[args.index("-allowProvisioningUpdates") + 1 :]))
        print("Protokoll von Apple")
        sys.exit(1 if os.environ.get("REJECTED") else 0)
    elif args[0] == "-exportArchive":
        program = Path(args[args.index("-exportPath") + 1]) / "Amiscara Annotate.app/Contents/MacOS/app"
        program.parent.mkdir(parents=True)
        program.write_text("Programm")
        # Eine Bibliothek neben dem Programm, wie eine Binärdatei mit NUL-Bytes.
        library = program.parent.parent / "Frameworks/lib"
        library.parent.mkdir()
        library.write_bytes(b"\0" + os.environ.get("PATH_IN_LIBRARY", "").encode() + b"\0")
        if os.environ.get("UNREADABLE"):
            library.chmod(0)
elif name == "xcodegen":
    with open(state / "build", "a") as file:
        file.write(" ".join([name, *args]) + "\n")
elif name in ("cargo", "spctl"):
    pass
elif name == "curl" and any(a.startswith("https://toolwerk.github.io/amiscara-annotate/") for a in args):
    page = next(a for a in args if a.startswith("https://")).split("?")[0].rsplit("/", 1)[1]
    source = state / "site" / page
    if not source.exists():
        sys.exit(22)
    shutil.copy(source, args[args.index("-o") + 1])
elif name == "curl":
    url = next(a for a in args if a.startswith("https://")).split("?")[0]
    tag, file = url.split("/releases/download/")[1].split("/")
    source = releases / tag / file
    if tag in os.environ.get("OFFLINE", "").split():
        if "-w" in args:
            print(503, end="")
            sys.exit(0)
        sys.exit(22)
    if tag in os.environ.get("OTHER_FILE", "").split():
        Path(args[args.index("-o") + 1]).write_bytes(b"anders")
        sys.exit(0)
    if source.exists():
        shutil.copy(source, args[args.index("-o") + 1])
    if "-w" in args:
        print(200 if source.exists() else 404, end="")
    sys.exit(0 if source.exists() or "-w" in args else 22)
elif args[:2] == ["repo", "view"]:
    print(os.environ.get("VISIBILITY", "PUBLIC"))
elif args[0] == "release":
    command, tag = args[1:3]
    folder = releases / tag
    files = [a for a in args[3:] if a.endswith((".zip", ".xml"))]
    if command == "view":
        if not folder.exists():
            sys.exit("release not found")
        print(json.dumps({"isDraft": (state / f"draft-{tag}").exists(), "assets": [
            {"name": f.name, "digest": "sha256:" + hashlib.sha256(f.read_bytes()).hexdigest()}
            for f in sorted(folder.iterdir())]}))
        sys.exit(0)
    flags = " ".join(a for a in args[3:] if a in ("--latest", "--latest=false", "--prerelease", "--clobber", "--draft=false"))
    log(f"{command} {tag} {flags} {' '.join(Path(f).name for f in files)}")
    if os.environ.get("FAIL_AT") == f"{command} {tag}":
        sys.exit(1)
    folder.mkdir(parents=True, exist_ok=True)
    if command == "edit" and "--draft=false" in args:
        (state / f"draft-{tag}").unlink(missing_ok=True)
    for file in files:
        shutil.copy(file, folder)
'''


def sign_feed(feed):
    """Hängt einen Signaturblock an wie sign_update, mit der Signatur der Attrappe."""
    content = feed.read_bytes()
    signature = base64.b64encode(hashlib.sha512(content).digest()).decode()
    feed.write_bytes(content + f"<!-- sparkle-signatures:\nedSignature: {signature}\nlength: {len(content)}\n-->\n".encode())


def write_feed(folder, version="1.2.3", build="7", url=URL):
    archive = folder / "app.zip"
    if not archive.exists():
        archive.write_bytes(b"zip")
    notes = folder / "notes.md"
    notes.write_text("- Neu & <gut>\n", encoding="utf-8")
    feed = folder / "appcast.xml"
    code = appcast.main(
        ["write", str(feed), "--version", version, "--build", build, "--minimum-system", "15.0", "--url", url]
        + ["--zip", str(archive), "--signature", "c2ln", "--notes", str(notes), "--feed", "https://example.org/f.xml"]
    )
    return code, feed, archive


class Folder(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()


class Feed(Folder):
    def test_has_exactly_this_version(self):
        code, feed, _ = write_feed(self.folder)
        self.assertEqual(code, 0)
        item = appcast.only_item(feed)
        self.assertEqual(item.findtext(appcast.tag("version")), "7")
        self.assertEqual(item.findtext(appcast.tag("shortVersionString")), "1.2.3")
        self.assertEqual(item.findtext(appcast.tag("minimumSystemVersion")), "15.0")
        self.assertEqual(item.findtext("description"), "- Neu & <gut>")
        self.assertEqual(item.find("description").get(appcast.tag("format")), "markdown")
        self.assertEqual(
            item.find("enclosure").attrib,
            {"url": URL, "length": "3", "type": "application/octet-stream", appcast.tag("edSignature"): "c2ln"},
        )

    def test_check_finds_a_feed_of_another_build(self):
        _, feed, archive = write_feed(self.folder)
        sign_feed(feed)
        same = {"--version": "1.2.3", "--build": "7", "--url": URL, "--zip": str(archive)}

        def check(**changes):
            options = {**same, **{f"--{key}": value for key, value in changes.items()}}
            return appcast.main(["check", str(feed)] + [part for pair in options.items() for part in pair])

        self.assertEqual(check(), 0)
        self.assertEqual(check(build="8"), 1)
        self.assertEqual(check(url=URL + "x"), 1)
        archive.write_bytes(b"other")
        self.assertEqual(check(), 1)

    def test_check_needs_a_complete_signature(self):
        _, feed, archive = write_feed(self.folder)
        options = ["check", str(feed), "--version", "1.2.3", "--build", "7", "--url", URL, "--zip", str(archive)]
        self.assertEqual(appcast.main(options), 1)
        sign_feed(feed)
        self.assertEqual(appcast.main(options), 0)
        self.assertEqual(appcast.main(["build", str(feed)]), 0)
        signed = feed.read_bytes()
        for broken in (
            signed.replace(b"length: ", b"length: 1"),
            signed.replace(b"edSignature: ", b"edSignature: x"),
            signed[:-4],
            signed + b"<!-- danach -->\n",
        ):
            feed.write_bytes(broken)
            self.assertEqual(appcast.main(options), 1, broken[-40:])

    def test_broken_feed_has_no_build(self):
        feed = self.folder / "feed.xml"
        for text in ("<rss><channel/></rss>", "<html>", "<rss><channel><item/></channel></rss>"):
            feed.write_text(text)
            self.assertEqual(appcast.main(["build", str(feed)]), 1, text)


@unittest.skipUnless(sys.platform == "darwin", "die Release-Skripte laufen nur auf dem Mac")
class Scripts(Folder):
    """Kopie der Skripte in einem eigenen Repo mit eigenem origin, Version 1.2.3, Build 7."""

    def setUp(self):
        super().setUp()
        self.repo = self.folder / "repo"
        self.state = self.folder / "state"
        tools = self.folder / "bin"
        for path in (self.repo / "scripts", self.repo / "tools/release", self.state / "releases", tools):
            path.mkdir(parents=True)
        for name in ("publish.sh", "publish-site.sh", "release.sh", "testflight.sh", "bump-build.sh", "sparkle-feed.sh", "apple-common.sh"):
            shutil.copy(ROOT / "scripts" / name, self.repo / "scripts")
        for name in ("licenses.sh", "fetch-pdfium.sh", "build-ffi.sh"):
            (self.repo / "scripts" / name).write_text(f'#!/bin/sh\necho "{name} $*" >>"$STATE/build"\n')
            (self.repo / "scripts" / name).chmod(0o755)
        shutil.copy(ROOT / "tools/release/appcast.py", self.repo / "tools/release")
        (self.repo / "tools/privacy").mkdir()
        (self.repo / "tools/privacy/check.py").write_text("")
        # Die Seiten so, wie sie nach der Freigabe aussehen, und schon veröffentlicht.
        shutil.copytree(ROOT / "site", self.repo / "site")
        for page in (self.repo / "site").glob("*.html"):
            page.write_text(re.sub(r"__[A-Z_]+__", "Text", page.read_text(encoding="utf-8")), encoding="utf-8")
        shutil.copytree(self.repo / "site", self.state / "site")
        spec = self.repo / "apps/AmiscaraAnnotate/project.yml"
        spec.parent.mkdir(parents=True)
        text = (ROOT / "apps/AmiscaraAnnotate/project.yml").read_text(encoding="utf-8")
        for name, value in (("MARKETING_VERSION", '"1.2.3"'), ("CURRENT_PROJECT_VERSION", '"7"'), ("SUPublicEDKey", KEY), ("AmiscaraSiteURL", SITE)):
            text = with_value(text, name, value)
        spec.write_text(text, encoding="utf-8")
        self.spec = spec
        (self.repo / "Cargo.toml").write_text('version = "1.2.3"\n')
        (self.repo / "docs").mkdir()
        (self.repo / "docs/messwerte.md").write_text("### 1.2.3, vor dem Release\n")
        (self.repo / ".gitignore").write_text("target/\n")
        notes = self.repo / "docs/versionshinweise/1.2.3.md"
        notes.parent.mkdir()
        notes.write_text("Neu\n")
        for name in (
            *("gh", "curl", "ditto", "codesign", "xcrun", "cargo", "xcodebuild", "xcodegen", "security"),
            *("lipo", "file", "spctl"),
        ):
            (tools / name).write_text(STUB)
            (tools / name).chmod(0o755)
        self.environment = {
            "PATH": f"{tools}:/usr/bin:/bin:/usr/sbin:/sbin",
            "HOME": str(self.folder),
            "STATE": str(self.state),
            "PUBLISH_WAIT": "0",
            "GIT_CONFIG_NOSYSTEM": "1",
            "LANG": "de_DE.UTF-8",
        }
        for who in ("AUTHOR", "COMMITTER"):
            self.environment.update({f"GIT_{who}_NAME": "Test", f"GIT_{who}_EMAIL": "test@example.org"})
        # Sparkle ist ein Repo mit einem Commit, den die Kopie von apple-common.sh erwartet.
        sparkle = self.folder / "sparkle"
        self.environment["SPARKLE"] = str(sparkle)
        self.git("init", "-q", str(sparkle))
        self.git("-C", str(sparkle), "commit", "-q", "--allow-empty", "-m", "Sparkle")
        common = self.repo / "scripts/apple-common.sh"
        commit = self.git("-C", str(sparkle), "rev-parse", "HEAD").strip()
        common.write_text(re.sub(r"(?m)^sparkle_commit=.*$", f"sparkle_commit={commit}", common.read_text()))
        self.git("init", "-q", "--bare", str(self.folder / "origin.git"))
        self.git("init", "-q", "-b", "main")
        self.git("remote", "add", "origin", str(self.folder / "origin.git"))
        self.commit()
        self.out = self.repo / "target/release-app"
        self.out.mkdir(parents=True)
        self.archive = self.out / "Amiscara-Annotate-1.2.3-7.zip"
        self.archive.write_bytes(b"app")
        (self.out / "commit").write_text(self.git("rev-parse", "HEAD"))
        # Sparkles Werkzeuge, wie scripts/release.sh sie hinterlässt.
        self.sparkle = self.out / "derived/SourcePackages/artifacts/sparkle/Sparkle/bin"
        self.sparkle.mkdir(parents=True)
        for name in ("generate_keys", "sign_update"):
            (self.sparkle / name).write_text(STUB)
            (self.sparkle / name).chmod(0o755)
        self.feed(self.out, "1.2.3", "7", self.archive)

    def git(self, *arguments):
        done = subprocess.run(
            ["git", *arguments], cwd=self.repo, env=self.environment, check=True, capture_output=True, text=True
        )
        return done.stdout

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-q", "--allow-empty", "-m", "Stand")
        self.git("push", "-q", "origin", "main")

    def feed(self, folder, version, build, archive):
        folder.mkdir(parents=True, exist_ok=True)
        appcast.main(
            ["write", str(folder / "appcast.xml"), "--version", version, "--build", build, "--minimum-system", "15.0"]
            + ["--url", URL, "--zip", str(archive), "--signature", "c2ln", "--feed", "https://example.org/f.xml"]
            + ["--notes", str(self.repo / "docs/versionshinweise/1.2.3.md")]
        )
        sign_feed(folder / "appcast.xml")

    def run_script(self, name, answer="", argument=None, **environment):
        return subprocess.run(
            ["/bin/bash", f"scripts/{name}"] + ([argument] if argument else []),
            cwd=self.repo,
            env={**self.environment, **environment},
            input=answer,
            capture_output=True,
            text=True,
        )

    def log(self):
        path = self.state / "log"
        return path.read_text().splitlines() if path.exists() else []


class Release(Scripts):
    def assert_stops(self, message, built=False, **environment):
        done = self.run_script("release.sh", **environment)
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn(message, done.stderr)
        self.assertEqual("xcodebuild archive" in self.log(), built)
        self.assertFalse((self.out / "commit").exists() and built)

    def change(self, name, value):
        self.spec.write_text(with_value(self.spec.read_text(encoding="utf-8"), name, value), encoding="utf-8")
        self.commit()

    def test_builds_what_publish_accepts(self):
        done = self.run_script("release.sh")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(appcast.build(self.out / "appcast.xml"), "7")
        self.assertIn(b"<!-- sparkle-signatures:\nedSignature: ", (self.out / "appcast.xml").read_bytes())
        self.assertEqual(self.run_script("publish.sh", "1.2.3\n").returncode, 0)

    def test_dry_run_cannot_be_published(self):
        self.assertEqual(self.run_script("release.sh", argument="--skip-notarize").returncode, 0)
        self.assertEqual([path.name for path in self.out.glob("*.zip")], ["Amiscara-Annotate-1.2.3-7-unnotarized.zip"])
        self.assertFalse((self.out / "appcast.xml").exists())

    def test_missing_certificate_or_login_stops(self):
        self.assert_stops("Zertifikat „Developer ID Application“", NO_IDENTITY="1")
        self.assert_stops("notarytool kann sich nicht anmelden", FAIL="xcrun notarytool history")
        self.assert_stops("nur zusammen setzen", APPLE_API_KEY_ID="x")

    def test_other_sparkle_commit_stops(self):
        self.git("-C", self.environment["SPARKLE"], "commit", "-q", "--allow-empty", "-m", "verschoben")
        self.assert_stops("Sparkle kommt aus Commit")

    def test_weak_signature_or_missing_architecture_stops(self):
        self.assert_stops("ohne gehärtete Laufzeit", built=True, NOT_HARDENED="1")
        self.assert_stops("nicht für arm64 und x86_64", built=True, ARCHS="arm64")

    def test_path_of_the_home_folder_stops(self):
        path = f"{self.environment['HOME']}/.cargo/registry/src/lib.rs"
        self.assert_stops("Pfade unter", built=True, PATH_IN_LIBRARY=path)
        self.assertEqual(list(self.out.glob("Amiscara*.zip")), [])

    def test_file_that_cannot_be_searched_stops(self):
        self.assert_stops("nicht nach Pfaden durchsuchen", built=True, UNREADABLE="1")

    def test_rejected_notarization_stops_and_keeps_the_reason(self):
        self.assert_stops("Status: Invalid", built=True, NOTARY="Invalid")
        self.assertEqual((self.out / "notarize-log.json").read_text(), "Grund")
        self.assertEqual(list(self.out.glob("Amiscara*.zip")), [])

    def test_foreign_key_or_signature_stops(self):
        self.assert_stops("passt nicht zu SUPublicEDKey", built=True, KEYCHAIN_KEY="C" * 43 + "=")
        self.assert_stops("unerwartete Ausgabe von sign_update", built=True, SIGNATURE="kaputt")

    def test_feed_with_a_bad_signature_stops(self):
        self.assert_stops("Die Signatur von target/release-app/appcast.xml ist ungültig", built=True, BAD_FEED_SIGNATURE="1")
        self.assert_stops(
            "appcast.xml ließ sich nicht signieren", built=True,
            FAIL="sign_update --account amiscara-annotate --disable-signing-warning",
        )
        self.assert_stops("fehlt im Schlüsselbund", built=True, FAIL="generate_keys")

    def test_placeholder_of_the_key_stops_with_a_hint(self):
        self.change("SUPublicEDKey", "__SPARKLE_PUBLIC_KEY__")
        self.assert_stops("docs/release.md, Schritt 1")

    def test_site_with_placeholders_or_not_published_stops(self):
        self.change("AmiscaraSiteURL", "__SITE_URL__")
        self.assert_stops("AmiscaraSiteURL")
        self.change("AmiscaraSiteURL", SITE)
        page = self.repo / "site/datenschutz.html"
        page.write_text(page.read_text(encoding="utf-8") + "neu", encoding="utf-8")
        self.commit()
        self.assert_stops("datenschutz.html fehlt oder hat einen anderen Stand")
        page.write_text("__STAND__", encoding="utf-8")
        self.commit()
        self.assert_stops("Platzhalter: __STAND__")

    def test_missing_privacy_manifest_stops(self):
        (self.repo / "tools/privacy/check.py").write_text("raise SystemExit('Angabe fehlt')")
        self.commit()
        self.assert_stops("Angabe fehlt", built=True)

    def test_new_file_stops(self):
        (self.repo / "neu.txt").write_text("x")
        self.assert_stops("nicht sauber")

    def test_other_version_in_cargo_stops(self):
        (self.repo / "Cargo.toml").write_text('version = "1.2.4"\n')
        self.assert_stops("Version verschieden")

    def test_missing_notes_or_measurements_stop(self):
        (self.repo / "docs/messwerte.md").write_text("### 1.2.30\n")
        self.commit()
        self.assert_stops("keinen Abschnitt für 1.2.3")
        (self.repo / "docs/versionshinweise/1.2.3.md").write_text(" \n")
        self.assert_stops("fehlt oder ist leer")

    def test_tag_on_origin_stops(self):
        self.git("push", "-q", "origin", "HEAD:refs/tags/v1.2.3")
        self.assert_stops("schon auf origin")

    def test_build_not_above_the_published_stops(self):
        self.feed(self.state / "releases/updates", "1.2.2", "7", self.archive)
        self.assert_stops("nicht höher als der veröffentlichte (7)")

    def test_build_of_a_withdrawn_version_stops(self):
        """Der Feed zeigt wieder auf Build 6, Build 7 ist aber schon installiert."""
        self.git("push", "-q", "origin", "HEAD:refs/tags/v1.2.2")
        self.feed(self.state / "releases/updates", "1.2.1", "6", self.archive)
        self.assert_stops("nicht höher als der veröffentlichte (7)")

    def test_unreadable_feed_stops(self):
        self.assert_stops("ließ sich nicht lesen", OFFLINE="updates")

    def test_bump_build_counts_up_and_leaves_other_values_alone(self):
        before = self.spec.read_text(encoding="utf-8")
        self.assertEqual(self.run_script("bump-build.sh").returncode, 0)
        self.assertEqual(self.spec.read_text(encoding="utf-8"), with_value(before, "CURRENT_PROJECT_VERSION", '"8"'))
        self.change("CURRENT_PROJECT_VERSION", '"1.2"')
        before = self.spec.read_text(encoding="utf-8")
        self.assertEqual(self.run_script("bump-build.sh").returncode, 1)
        self.assertEqual(self.spec.read_text(encoding="utf-8"), before)


class Publish(Scripts):
    def publish(self, answer="1.2.3\n", **environment):
        return self.run_script("publish.sh", answer, **environment)

    def assert_nothing_published(self, done, message):
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn(message, done.stderr)
        self.assertEqual(self.log(), [])
        self.assertEqual(self.git("ls-remote", "--tags", "origin"), "")

    def test_release_comes_before_the_feed_and_is_latest(self):
        done = self.publish()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(
            self.log(),
            [
                "create v1.2.3 --latest Amiscara-Annotate-1.2.3-7.zip appcast.xml",
                "create updates --prerelease --latest=false ",
                "upload updates --clobber appcast.xml",
            ],
        )
        self.assertIn("refs/tags/v1.2.3", self.git("ls-remote", "--tags", "origin"))

    def test_later_version_only_replaces_the_feed(self):
        self.feed(self.state / "releases/updates", "1.2.2", "6", self.archive)
        done = self.publish()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertNotIn("create updates --prerelease --latest=false ", self.log())
        self.assertEqual(appcast.build(self.state / "releases/updates/appcast.xml"), "7")

    def test_bad_signature_missing_ticket_or_unreadable_feed_stop(self):
        self.assert_nothing_published(self.publish(FAIL="codesign --verify"), "Signatur der App")
        self.assert_nothing_published(self.publish(FAIL="xcrun stapler validate"), "nicht notarisiert")
        self.assert_nothing_published(self.publish(OFFLINE="updates"), "ließ sich nicht lesen")

    def test_feed_waits_until_everybody_can_load_the_zip(self):
        for environment, message in (({"OFFLINE": "v1.2.3"}, "nicht laden"), ({"OTHER_FILE": "v1.2.3"}, "andere Datei")):
            done = self.publish(**environment)
            self.assertEqual(done.returncode, 1)
            self.assertIn(message, done.stderr)
            self.assertFalse((self.state / "releases/updates").exists())

    def test_draft_with_half_a_file_is_filled_and_released(self):
        draft = self.state / "releases/v1.2.3"
        draft.mkdir()
        (draft / self.archive.name).write_bytes(b"a")
        (self.state / "draft-v1.2.3").touch()
        done = self.publish()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual((draft / self.archive.name).read_bytes(), b"app")
        self.assertIn("edit v1.2.3 --draft=false --latest ", self.log())

    def test_unsigned_or_changed_feed_stops(self):
        feed = self.out / "appcast.xml"
        signed = feed.read_bytes()
        feed.write_bytes(signed[: signed.rfind(b"<!-- sparkle-signatures:")])
        self.assert_nothing_published(self.publish(), "Feed ohne Signatur")
        # Gleich lang, aber geändert: Nur die Prüfung mit dem Schlüssel merkt es.
        feed.write_bytes(signed.replace(b"Neu", b"Alt"))
        self.assert_nothing_published(self.publish(), "nicht mit dem Schlüssel für die Updates signiert")

    def test_foreign_key_in_the_keychain_stops(self):
        self.assert_nothing_published(self.publish(KEYCHAIN_KEY="C" * 43 + "="), "passt nicht zu SUPublicEDKey")
        self.assert_nothing_published(self.publish(FAIL="generate_keys"), "fehlt im Schlüsselbund")
        shutil.rmtree(self.sparkle)
        self.assert_nothing_published(self.publish(), "Sparkles Werkzeuge fehlen")

    def test_private_repo_stops_before_anything(self):
        self.assert_nothing_published(self.publish(VISIBILITY="PRIVATE"), "nicht öffentlich (PRIVATE)")

    def test_needs_the_typed_version(self):
        for answer in ("", "j\n"):
            self.assert_nothing_published(self.publish(answer), "Nichts veröffentlicht")

    def test_build_of_another_commit_stops(self):
        self.commit()
        self.assert_nothing_published(self.publish(), "aus einem anderen Commit")

    def test_lower_build_than_published_stops(self):
        self.feed(self.state / "releases/updates", "1.2.2", "8", self.archive)
        self.assert_nothing_published(self.publish(), "kleiner als der veröffentlichte (8)")

    def test_continues_after_a_stop(self):
        self.assertEqual(self.publish(FAIL_AT="create updates").returncode, 1)
        self.assertEqual(self.publish().returncode, 0)
        self.assertEqual(self.log().count("create v1.2.3 --latest Amiscara-Annotate-1.2.3-7.zip appcast.xml"), 1)
        self.assertTrue((self.state / "releases/updates/appcast.xml").exists())

    def test_continues_when_main_moved_on(self):
        self.assertEqual(self.publish(FAIL_AT="create updates").returncode, 1)
        built = self.git("rev-parse", "HEAD").strip()
        self.commit()
        self.git("checkout", "-q", built)
        done = self.publish()
        self.assertEqual(done.returncode, 0, done.stderr)

    def test_tag_that_cannot_be_pushed_is_removed_again(self):
        hook = self.folder / "origin.git/hooks/pre-receive"
        hook.write_text("#!/bin/sh\nexit 1\n")
        hook.chmod(0o755)
        self.assert_nothing_published(self.publish(), "ließ sich nicht auf origin legen")
        self.assertEqual(self.git("tag"), "")

    def test_first_run_needs_the_newest_main(self):
        built = self.git("rev-parse", "HEAD").strip()
        self.commit()
        self.git("checkout", "-q", built)
        self.assert_nothing_published(self.publish(), "nicht der Stand von origin/main")

    def test_published_zip_is_never_replaced(self):
        self.assertEqual(self.publish().returncode, 0)
        before = self.log()
        self.archive.write_bytes(b"neu")
        done = self.publish()
        self.assertEqual(done.returncode, 1)
        self.assertIn("andere Datei", done.stderr)
        self.assertEqual(self.log(), before)


class TestFlight(Scripts):
    def start(self, answer="7\n", argument=None, **environment):
        return self.run_script("testflight.sh", answer, argument, **environment)

    def assert_stops(self, message, built=False, answer="7\n", **environment):
        (self.state / "log").unlink(missing_ok=True)
        done = self.start(answer, **environment)
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn(message, done.stderr)
        self.assertEqual(self.log(), ["xcodebuild archive", "signed"] if built else [])
        self.assertEqual(self.git("tag"), "")

    def test_uploads_after_the_typed_build_and_sets_a_local_tag(self):
        done = self.start()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.log(), ["xcodebuild archive", "signed", "xcodebuild -exportArchive", "upload "])
        self.assertEqual(
            (self.state / "build").read_text().splitlines(),
            ["licenses.sh --check", "fetch-pdfium.sh ", "build-ffi.sh release", "xcodegen generate --quiet", "archive Release"],
        )
        self.assertEqual(self.git("rev-parse", "testflight-1.2.3-7^{commit}"), self.git("rev-parse", "HEAD"))
        self.assertEqual(self.git("ls-remote", "--tags", "origin"), "")
        self.assertIn("git push origin refs/tags/testflight-1.2.3-7", done.stdout)
        # Dieselbe Nummer nimmt Apple kein zweites Mal.
        self.assertIn("schon hochgeladen", self.start().stderr)

    def test_dry_run_neither_signs_nor_uploads(self):
        """Ohne Zertifikat, mit Änderungen im Arbeitsordner und ohne origin."""
        (self.repo / "neu.txt").write_text("x")
        self.git("remote", "remove", "origin")
        done = self.start(argument="--nur-archiv", NO_IDENTITY="1")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(self.log(), ["xcodebuild archive", "unsigned"])
        self.assertEqual(self.git("tag"), "")

    def test_nothing_goes_to_apple_without_the_build_number(self):
        for answer in ("", "j\n", "1.2.3\n"):
            self.assert_stops("Nichts hochgeladen", built=True, answer=answer)

    def test_change_during_the_build_stops(self):
        self.assert_stops("nicht sauber", built=True, DURING_BUILD="touch neu.txt")
        (self.repo / "neu.txt").unlink()
        self.assert_stops("während des Baus geändert", built=True, DURING_BUILD="git commit -q --allow-empty -m neu")

    def test_tag_that_fails_after_the_upload_comes_with_the_command(self):
        # Ein Ordner mit dem Namen des Tags hält Git vom Anlegen ab.
        done = self.start(DURING_BUILD="git update-ref refs/tags/testflight-1.2.3-7/x HEAD")
        self.assertEqual(done.returncode, 1)
        self.assertEqual(self.log()[-1], "upload ")
        commit = self.git("rev-parse", "HEAD").strip()
        self.assertIn(f"git tag -m TestFlight testflight-1.2.3-7 {commit}", done.stderr)

    def test_unknown_argument_stops(self):
        done = self.start(argument="--nur-archive")
        self.assertEqual(done.returncode, 1)
        self.assertIn("Aufruf: scripts/testflight.sh", done.stderr)
        self.assertEqual(self.log(), [])

    def test_api_key_goes_along_with_a_full_path(self):
        (self.repo / "target/key.p8").write_text("x")
        key = {"APPLE_API_KEY_PATH": "target/key.p8", "APPLE_API_KEY_ID": "K", "APPLE_API_ISSUER_ID": "I"}
        self.assertEqual(self.start(**key).returncode, 0)
        path = self.repo / "target/key.p8"
        self.assertEqual(
            self.log()[-1], f"upload -authenticationKeyPath {path} -authenticationKeyID K -authenticationKeyIssuerID I"
        )

    def test_bad_api_key_stops(self):
        self.assert_stops("nur zusammen setzen", APPLE_API_KEY_ID="K")
        self.assert_stops("zeigt auf keine Datei", APPLE_API_KEY_PATH="x", APPLE_API_KEY_ID="K", APPLE_API_ISSUER_ID="I")

    def test_rejected_upload_keeps_the_log_and_sets_no_tag(self):
        done = self.start(REJECTED="1")
        self.assertEqual(done.returncode, 1)
        self.assertIn("target/testflight/upload.log", done.stderr)
        self.assertEqual((self.repo / "target/testflight/upload.log").read_text(), "Protokoll von Apple\n")
        self.assertEqual(self.git("tag"), "")

    def test_preconditions_stop_before_the_build(self):
        self.assert_stops("Zertifikat „Apple Distribution“", NO_IDENTITY="1")
        (self.repo / "neu.txt").write_text("x")
        self.assert_stops("nicht sauber")
        self.git("add", ".")
        self.git("commit", "-qm", "nur hier")
        self.assert_stops("nicht der Stand von origin/main")
        (self.repo / "Cargo.toml").write_text('version = "1.2.4"\n')
        self.assert_stops("Version verschieden")

    def test_tag_on_origin_stops(self):
        self.git("push", "-q", "origin", "HEAD:refs/tags/testflight-1.2.3-7")
        self.assert_stops("schon hochgeladen")

    def test_mac_and_ipad_share_a_build_only_from_one_commit(self):
        self.git("push", "-q", "origin", "HEAD:refs/tags/v1.2.3")
        self.assertEqual(self.start().returncode, 0)
        self.git("push", "-q", "origin", ":refs/tags/v1.2.3")
        self.git("tag", "-d", "v1.2.3")
        self.commit()
        message = "Build 7 gibt es schon aus einem anderen Commit (Tag testflight-1.2.3-7)"
        self.assertIn(message, self.run_script("release.sh").stderr)
        self.git("tag", "-d", "testflight-1.2.3-7")
        self.git("push", "-q", "origin", "HEAD~1:refs/tags/v1.2.2")
        self.assertIn("anderen Commit (Tag v1.2.2)", self.start().stderr)

    def test_wrong_archive_stops(self):
        for environment, message in (
            ({"APP": '{"UIDeviceFamily": [1, 2]}'}, "UIDeviceFamily in Amiscara Annotate.app ist [1, 2]"),
            ({"APP": '{"ITSAppUsesNonExemptEncryption": null}'}, "ITSAppUsesNonExemptEncryption"),
            ({"APP": '{"CFBundleVersion": "6"}'}, "CFBundleVersion"),
            ({"APP": '{"CFBundleShortVersionString": "1.2.2"}'}, "CFBundleShortVersionString"),
            ({"APP": '{"CFBundleIdentifier": "net.staude.amiscara.annotate.bench"}'}, "CFBundleIdentifier"),
            ({"PDFIUM": '{"CFBundleSupportedPlatforms": ["iPhoneSimulator"]}'}, "CFBundleSupportedPlatforms"),
            ({"REMOVE": "Frameworks/pdfium.framework"}, "pdfium.framework fehlt in der App"),
            ({"APP": '{"MinimumOSVersion": "17.0"}'}, "MinimumOSVersion in Amiscara Annotate.app"),
            ({"PDFIUM": '{"MinimumOSVersion": "17.0"}'}, "MinimumOSVersion in pdfium.framework"),
            ({"REMOVE": "PrivacyInfo.xcprivacy"}, "PrivacyInfo.xcprivacy fehlt in Amiscara Annotate.app"),
            ({"REMOVE": "Frameworks/pdfium.framework/PrivacyInfo.xcprivacy"}, "fehlt in pdfium.framework"),
            ({"ADD": "Frameworks/Sparkle.framework"}, "Sparkle gehört nur in die Mac-App"),
            ({"PATH_IN_LIBRARY": f"{self.environment['HOME']}/src"}, "Pfade unter"),
        ):
            with self.subTest(message):
                self.assert_stops(message, built=True, **environment)

    def test_missing_privacy_manifest_entry_stops(self):
        (self.repo / "tools/privacy/check.py").write_text("raise SystemExit('Angabe fehlt')")
        self.commit()
        self.assert_stops("Angabe fehlt", built=True)

    def test_options_keep_the_build_internal_and_its_number(self):
        options = plistlib.loads((ROOT / "scripts/ExportOptions-TestFlight.plist").read_bytes())
        self.assertIs(options["testFlightInternalTestingOnly"], True)
        self.assertIs(options["manageAppVersionAndBuildNumber"], False)
        self.assertEqual((options["method"], options["destination"]), ("app-store-connect", "upload"))


class PublishSite(Scripts):
    def branch(self):
        return self.git("ls-remote", "origin", "refs/heads/gh-pages").split("\t")[0]

    def test_pushes_only_the_site_and_keeps_the_history(self):
        done = self.run_script("publish-site.sh", "ja\n")
        self.assertEqual(done.returncode, 0, done.stderr)
        first = self.branch()
        names = self.git("--git-dir", str(self.folder / "origin.git"), "ls-tree", "--name-only", first).split()
        self.assertEqual(sorted(names), sorted(path.name for path in (self.repo / "site").iterdir()))
        self.assertEqual(self.run_script("publish-site.sh").returncode, 0)
        self.assertEqual(self.branch(), first)
        (self.repo / "site/support.html").write_text("neu")
        self.commit()
        self.assertEqual(self.run_script("publish-site.sh", "ja\n").returncode, 0)
        parent = self.git("--git-dir", str(self.folder / "origin.git"), "rev-parse", "gh-pages^").strip()
        self.assertEqual(parent, first)

    def test_stops_without_yes_with_placeholders_or_changes(self):
        def assert_stops(message, answer="ja\n"):
            done = self.run_script("publish-site.sh", answer)
            self.assertEqual(done.returncode, 1, done.stdout)
            self.assertIn(message, done.stderr)
            self.assertEqual(self.branch(), "")

        assert_stops("Nichts veröffentlicht", answer="\n")
        page = self.repo / "site/support.html"
        page.write_text("anders")
        assert_stops("nicht sauber")
        self.git("commit", "-aqm", "nur hier")
        assert_stops("nicht der Stand von origin/main")
        page.write_text("__SUPPORT_EMAIL__")
        self.commit()
        assert_stops("Platzhalter: __SUPPORT_EMAIL__")


class Site(unittest.TestCase):
    """Die Seiten versprechen, nichts von anderen Adressen zu laden."""

    def test_loads_nothing_from_outside_and_links_exist(self):
        pages = sorted((ROOT / "site").glob("*.html"))
        self.assertEqual([page.name for page in pages], ["datenschutz.html", "index.html", "support.html"])
        for page in pages:
            tags = Tags(page.read_text(encoding="utf-8"))
            self.assertLessEqual(tags.names, ALLOWED_TAGS, page.name)
            for tag, target in tags.targets:
                if target.startswith(("__", "mailto:")) or (tag == "a" and target.startswith("https://")):
                    continue
                self.assertTrue((ROOT / "site" / target).is_file(), f"{page.name}: {target}")
        self.assertNotRegex((ROOT / "site/style.css").read_text(encoding="utf-8"), r"@import|url\(")

    def test_icon_is_the_current_one(self):
        icon = ROOT / "design/icon/desktop/icon.png"
        self.assertEqual((ROOT / "site/icon.png").read_bytes(), icon.read_bytes(), "scripts/icon.sh starten")

    def test_app_opens_pages_that_exist(self):
        source = (ROOT / "apps/AmiscaraAnnotate/AmiscaraAnnotate/App/SitePage.swift").read_text(encoding="utf-8")
        names = re.findall(r'case \w+ = "([^"]+)"', source)
        self.assertEqual(len(names), 2)
        for name in names:
            self.assertTrue((ROOT / "site" / name).is_file(), name)


ALLOWED_TAGS = set(
    "html head meta title link body header main footer a img h1 h2 p ul li br strong".split()
)


class Tags(HTMLParser):
    def __init__(self, text):
        super().__init__()
        self.names, self.targets = set(), []
        self.feed(text)

    def handle_starttag(self, tag, attrs):
        self.names.add(tag)
        self.targets += [(tag, value) for name, value in attrs if name in ("href", "src", "srcset", "style")]


def with_value(text, name, value):
    lines = text.splitlines(keepends=True)
    hits = [n for n, line in enumerate(lines) if line.strip().startswith(f"{name}:")]
    assert len(hits) == 1, f"{name}: {len(hits)} Zeilen in project.yml"
    indent = lines[hits[0]][: len(lines[hits[0]]) - len(lines[hits[0]].lstrip())]
    lines[hits[0]] = f"{indent}{name}: {value}\n"
    return "".join(lines)


if __name__ == "__main__":
    unittest.main()
