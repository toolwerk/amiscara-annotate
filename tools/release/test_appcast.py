#!/usr/bin/env python3
"""Tests für appcast.py und für scripts/publish.sh mit Attrappen statt GitHub und Apple."""

import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import appcast  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
KEY = "A" * 43 + "="
URL = "https://github.com/toolwerk/amiscara-annotate/releases/download/v1.2.3/Amiscara-Annotate-1.2.3-7.zip"

# Eine Attrappe für alle Werkzeuge, die GitHub, Apple oder das Netz ansprechen. Der Zustand
# (Releases mit Dateien) liegt als Ordner in $STATE, jeder ändernde Aufruf steht in $STATE/log.
STUB = r'''#!/usr/bin/env python3
import hashlib, json, os, shutil, sys
from pathlib import Path

name, args = Path(sys.argv[0]).name, sys.argv[1:]
state = Path(os.environ["STATE"])
releases = state / "releases"

def log(line):
    with open(state / "log", "a") as file:
        file.write(line + "\n")

if name == "ditto":
    (Path(args[-1]) / "Amiscara Annotate.app").mkdir(parents=True)
elif name in ("codesign", "xcrun"):
    sys.exit(0)
elif name == "curl":
    url = next(a for a in args if a.startswith("https://")).split("?")[0]
    tag, file = url.split("/releases/download/")[1].split("/")
    source = releases / tag / file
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
        print(json.dumps({"isDraft": False, "assets": [
            {"name": f.name, "digest": "sha256:" + hashlib.sha256(f.read_bytes()).hexdigest()}
            for f in folder.iterdir()]}))
        sys.exit(0)
    flags = " ".join(a for a in args[3:] if a in ("--latest", "--latest=false", "--prerelease", "--clobber"))
    log(f"{command} {tag} {flags} {' '.join(Path(f).name for f in files)}")
    if os.environ.get("FAIL_AT") == f"{command} {tag}":
        sys.exit(1)
    folder.mkdir(parents=True, exist_ok=True)
    for file in files:
        shutil.copy(file, folder)
'''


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
        same = {"--version": "1.2.3", "--build": "7", "--url": URL, "--zip": str(archive)}

        def check(**changes):
            options = {**same, **{f"--{key}": value for key, value in changes.items()}}
            return appcast.main(["check", str(feed)] + [part for pair in options.items() for part in pair])

        self.assertEqual(check(), 0)
        self.assertEqual(check(build="8"), 1)
        self.assertEqual(check(url=URL + "x"), 1)
        archive.write_bytes(b"other")
        self.assertEqual(check(), 1)

    def test_broken_feed_has_no_build(self):
        feed = self.folder / "feed.xml"
        for text in ("<rss><channel/></rss>", "<html>", "<rss><channel><item/></channel></rss>"):
            feed.write_text(text)
            self.assertEqual(appcast.main(["build", str(feed)]), 1, text)


@unittest.skipUnless(sys.platform == "darwin", "publish.sh läuft nur auf dem Mac")
class Publish(Folder):
    def setUp(self):
        super().setUp()
        self.repo = self.folder / "repo"
        self.state = self.folder / "state"
        tools = self.folder / "bin"
        for path in (self.repo / "scripts", self.repo / "tools/release", self.state / "releases", tools):
            path.mkdir(parents=True)
        for name in ("publish.sh", "apple-common.sh"):
            shutil.copy(ROOT / "scripts" / name, self.repo / "scripts")
        shutil.copy(ROOT / "tools/release/appcast.py", self.repo / "tools/release")
        spec = self.repo / "apps/AmiscaraAnnotate/project.yml"
        spec.parent.mkdir(parents=True)
        text = (ROOT / "apps/AmiscaraAnnotate/project.yml").read_text(encoding="utf-8")
        for name, value in (("MARKETING_VERSION", '"1.2.3"'), ("CURRENT_PROJECT_VERSION", '"7"'), ("SUPublicEDKey", KEY)):
            text = appcast_sub(text, name, value)
        spec.write_text(text, encoding="utf-8")
        (self.repo / ".gitignore").write_text("target/\n")
        notes = self.repo / "docs/versionshinweise/1.2.3.md"
        notes.parent.mkdir(parents=True)
        notes.write_text("Neu\n")
        for name in ("gh", "curl", "ditto", "codesign", "xcrun"):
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
        self.git("init", "-q", "--bare", str(self.folder / "origin.git"))
        self.git("init", "-q", "-b", "main")
        self.git("remote", "add", "origin", str(self.folder / "origin.git"))
        self.commit()
        self.out = self.repo / "target/release-app"
        self.out.mkdir(parents=True)
        self.archive = self.out / "Amiscara-Annotate-1.2.3-7.zip"
        self.archive.write_bytes(b"app")
        (self.out / "commit").write_text(self.git("rev-parse", "HEAD"))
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

    def publish(self, answer="1.2.3\n", **environment):
        return subprocess.run(
            ["/bin/bash", "scripts/publish.sh"],
            cwd=self.repo,
            env={**self.environment, **environment},
            input=answer,
            capture_output=True,
            text=True,
        )

    def log(self):
        path = self.state / "log"
        return path.read_text().splitlines() if path.exists() else []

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

    def test_published_zip_is_never_replaced(self):
        self.assertEqual(self.publish().returncode, 0)
        before = self.log()
        self.archive.write_bytes(b"neu")
        done = self.publish()
        self.assertEqual(done.returncode, 1)
        self.assertIn("andere Datei", done.stderr)
        self.assertEqual(self.log(), before)


def appcast_sub(text, name, value):
    lines = text.splitlines(keepends=True)
    hits = [n for n, line in enumerate(lines) if line.strip().startswith(f"{name}:")]
    assert len(hits) == 1, f"{name}: {len(hits)} Zeilen in project.yml"
    indent = lines[hits[0]][: len(lines[hits[0]]) - len(lines[hits[0]].lstrip())]
    lines[hits[0]] = f"{indent}{name}: {value}\n"
    return "".join(lines)


if __name__ == "__main__":
    unittest.main()
