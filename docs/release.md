# Mac-App veröffentlichen

Die Mac-App kommt als Zip mit Developer ID, von Apple notarisiert, aus den GitHub-Releases von `toolwerk/amiscara-annotate` und aktualisiert sich danach selbst mit Sparkle. Bauen (`scripts/release.sh`) und Veröffentlichen (`scripts/publish.sh`) sind zwei Befehle, damit sich jede Version vorher ausprobieren lässt.

## Einmal einrichten

Alle Befehle im Hauptordner des Repos. Schlüssel und Passwörter gehören nur in den Schlüsselbund und in den Passwortmanager, nie ins Repo.

1. **Schlüssel für die Updates erzeugen.** Die Werkzeuge laden, dann den Schlüssel anlegen (der Mac fragt nach dem Zugriff auf den Schlüsselbund):

   ```sh
   (cd apps/AmiscaraAnnotate && xcodegen generate)
   xcodebuild -resolvePackageDependencies -project apps/AmiscaraAnnotate/AmiscaraAnnotate.xcodeproj -scheme AmiscaraAnnotate -derivedDataPath target/xcode
   test "$(git -C target/xcode/SourcePackages/checkouts/Sparkle rev-parse HEAD)" = "$(sed -n 's/^sparkle_commit=//p' scripts/apple-common.sh)" &&
     target/xcode/SourcePackages/artifacts/sparkle/Sparkle/bin/generate_keys --account amiscara-annotate
   ```

   Die Zeile mit `test` vergleicht Sparkle mit dem festgehaltenen Commit. Kommt keine Ausgabe, passt er nicht: dann nicht weitermachen.

   Die Ausgabe zeigt den **öffentlichen** Schlüssel (44 Zeichen). Ihn in `apps/AmiscaraAnnotate/project.yml` bei `SUPublicEDKey` statt `__SPARKLE_PUBLIC_KEY__` eintragen und per PR einchecken. Bis dahin sucht keine Fassung nach Updates, und `scripts/release.sh` bricht mit einem Hinweis hierher ab.

   Danach den **geheimen** Schlüssel sichern: mit `generate_keys --account amiscara-annotate -x <datei>` in eine Datei außerhalb des Repos schreiben, in den Passwortmanager legen, Datei löschen. Geht er verloren, nehmen installierte Apps keine Updates mehr an. Auf einem anderen Mac kommt er mit `generate_keys --account amiscara-annotate -f <datei>` in den Schlüsselbund, danach die Datei löschen.
2. **Zugang zur Notarisierung hinterlegen.** `notarytool` fragt nach der Apple-ID und einem App-spezifischen Passwort (account.apple.com):

   ```sh
   xcrun notarytool store-credentials AmiscaraAnnotate --team-id 7N2W4T6UPV
   ```

   Gibt es auf dem Mac schon ein Profil desselben Teams, reicht `NOTARY_PROFILE=<name>` vor `scripts/release.sh`. Statt eines Profils gehen auch `APPLE_API_KEY_PATH`, `APPLE_API_KEY_ID` und `APPLE_API_ISSUER_ID`, immer alle drei.
3. **Repo öffentlich schalten,** falls es das nicht ist (GitHub, „Settings“ › „General“ › „Danger Zone“). Aus einem privaten Repo lädt keine installierte App; `scripts/publish.sh` prüft das und bricht sonst ab. „Immutable releases“ muss in den Einstellungen des Repos aus bleiben, weil der Feed mit jeder Version ersetzt wird.

Dazu gehört das Zertifikat „Developer ID Application“ des Teams im Anmelde-Schlüsselbund.

## Eine Version veröffentlichen

1. **Vorbereiten, per PR:**
   - Version in `MARKETING_VERSION` (`apps/AmiscaraAnnotate/project.yml`) und `version` (`Cargo.toml`, danach `cargo check` für `Cargo.lock`) gleich setzen, die erste ist `0.1.0`.
   - `scripts/bump-build.sh` zählt die Build-Nummer hoch. Sparkle vergleicht nur sie, jede Version braucht deshalb eine höhere. Bei der allerersten kann sie bleiben.
   - `docs/versionshinweise/<version>.md`: kurze Hinweise für Nutzer in Markdown, ohne Nummern von Issues. Sie stehen im Fenster des Updates und am Release.
   - `scripts/bench.sh --bericht` trägt die Messwerte in `docs/messwerte.md` ein.
   - `CHANGELOG.md`: „Unreleased“ zur Version machen.
2. **Bauen:** auf dem Stand von `main` `scripts/release.sh` starten. Es lädt die App zur Notarisierung zu Apple hoch und wartet auf das Ergebnis.
3. **Ausprobieren:** die App aus `target/release-app/export/` öffnen, oder gleich mit `scripts/release.sh --install` nach `/Applications` bauen. Vor dem ersten Wechsel von einer Testversion den Datenordner `~/Library/Application Support/net.staude.amiscara.annotate` sichern: Die Testversion ist anders signiert, der Mac kann einmal neu nach Ordnern und gemerkten Passwörtern fragen.
4. **Veröffentlichen:** `scripts/publish.sh`, zur Bestätigung die Version eintippen. Bricht es ab, dasselbe auf demselben Commit erneut starten, auch wenn `main` inzwischen weiter ist: Was schon da ist, bleibt.
5. **Prüfen:** das Zip vom Release im Browser laden und öffnen; in einer älteren Version „Nach Updates suchen…“ wählen.

## Was die Skripte tun

- **`scripts/release.sh`** prüft zuerst und baut erst dann: Zertifikat, Anmeldung bei `notarytool`, Schlüssel eingetragen, sauberer Arbeitsordner (auch keine neuen Dateien), gleiche Version in `Cargo.toml`, Tag `v<version>` noch frei, Build höher als der im Feed und in jedem Tag `v…`, Hinweise und Messwerte vorhanden, `scripts/licenses.sh --check`. Danach Kern im Release-Profil, Abgleich von Sparkle mit dem festgehaltenen Commit (`sparkle_commit` in `scripts/apple-common.sh`), Archiv und Export mit Developer ID, Suche nach Pfaden aus dem Benutzerordner in allen Dateien der App (sie verrieten den Benutzernamen, `scripts/build-ffi.sh` ersetzt ihn im Release durch `~`), Prüfung jeder ausführbaren Datei und Bibliothek im Bundle (Team, Zeitstempel, gehärtete Laufzeit, arm64 und x86_64), Notarisierung, geheftetes Ticket, `spctl`, Zip und Feed. Lehnt Apple ab, steht der Grund in `target/release-app/notarize-log.json`.
- **`scripts/release.sh --skip-notarize`** ist der Probelauf: Er braucht nur das Zertifikat, lädt nichts zu Apple hoch und schreibt keinen Feed. Das Zip endet auf `-unnotarized` und ist nicht zum Weitergeben.
- **`scripts/sparkle-feed.sh`** signiert das Zip und schreibt `appcast.xml` mit genau dieser Version. Vorher vergleicht es den Schlüssel im Schlüsselbund mit `SUPublicEDKey`.
- **`scripts/publish.sh`** verlangt, dass das Repo öffentlich ist, der Arbeitsordner sauber und gleich `origin/main` (nach einem Abbruch reicht der getaggte Commit), das Zip aus genau diesem Commit gebaut und notarisiert ist. Reihenfolge: Tag, Release `v<version>` mit Zip und Feed, Probe-Download ohne Anmeldung, zuletzt der Feed im Release `updates`. Erst damit sehen installierte Apps die Version. Ein veröffentlichtes Zip ersetzt es nie.
- **Tests:** `tools/release/test_release.py` (in `scripts/check.sh`) prüft den Feed und den Ablauf von `release.sh`, `publish.sh` und `bump-build.sh` mit Attrappen statt GitHub, Apple und Schlüsselbund.

`target/release-app` leert jeder Lauf. Wer Absturzberichte einer Version auflösen will, hebt `AmiscaraAnnotate.xcarchive` daraus auf.

## Releases im Repo

| Release | Inhalt | „Latest“ |
|---|---|---|
| `v<version>` | Zip der Mac-App und ihr Feed | ja, die jüngste App |
| `updates` | nur `appcast.xml`, mit jeder Version ersetzt | nie (Vorabversion) |
| `pdfium-…` | PDFium-Pakete zum Bauen ([README](../third_party/pdfium/README.md)) | nein, mit `--latest=false` anlegen |

App und Skripte benutzen nie „Latest“, sondern feste Namen; ein falsches „Latest“ verwirrt also nur Menschen auf der Seite der Releases. Die Adresse des Feeds steht in jeder installierten App (`SUFeedURL`): Repo und Release `updates` nicht umbenennen oder löschen.

## Abgebrochen

Solange `target/release-app` noch da ist, hilft `scripts/publish.sh` auf demselben Commit. Ist der Ordner weg (jeder Lauf von `scripts/release.sh` leert ihn) und der Tag schon gesetzt, lehnt `scripts/release.sh` die Version ab:

- Release `v<version>` fehlt oder ist noch ein Entwurf (`gh release view v<version> -R toolwerk/amiscara-annotate`): Entwurf mit `gh release delete v<version> -R toolwerk/amiscara-annotate` und Tag mit `git push origin :refs/tags/v<version>` und `git tag -d v<version>` löschen, dann neu bauen.
- Release ist schon öffentlich: Tag und Zip bleiben. Eine neue Version mit höherem Build veröffentlichen.

## Zurückziehen

Eine installierte Version lässt sich nicht zurückholen, Sparkle installiert nie eine ältere. Damit niemand sonst sie bekommt:

1. Den Feed der vorigen Version wieder einsetzen. Bei der allerersten Version gibt es keinen, dann den Feed entfernen: `gh release delete-asset updates appcast.xml -R toolwerk/amiscara-annotate`.
2. Das fehlerhafte Release zum Entwurf machen, sein Zip ist dann nicht mehr zu laden, und „Latest“ auf die vorige Version setzen. Der Tag bleibt.
3. Eine korrigierte Version mit neuer Nummer und höherem Build veröffentlichen. Nur so kommen auch die weiter, die die fehlerhafte schon haben.

Schritt 1 und 2 mit voriger Version:

```sh
gh release download v<vorige version> -R toolwerk/amiscara-annotate -p appcast.xml -D target/zurueck --clobber &&
  gh release upload updates target/zurueck/appcast.xml -R toolwerk/amiscara-annotate --clobber &&
  gh release edit v<fehlerhafte version> -R toolwerk/amiscara-annotate --draft &&
  gh release edit v<vorige version> -R toolwerk/amiscara-annotate --latest
```
