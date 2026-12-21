# App veröffentlichen

Mac-App als Download und iPad-App über TestFlight (eigener Abschnitt unten). Die Mac-App kommt als Zip mit Developer ID, von Apple notarisiert, aus den GitHub-Releases von `toolwerk/amiscara-annotate` und aktualisiert sich danach selbst mit Sparkle. Sie verlangt einen Feed, der mit dem Schlüssel für die Updates signiert ist (`SURequireSignedFeed`, #357), und installiert nur ein Zip mit gültiger Signatur desselben Schlüssels. Einen Feed ohne gültige Signatur lehnt sie ab. Hält das 20 Tage an (gedacht für einen Wechsel des Schlüssels), nimmt Sparkle ihn eingeschränkt an, ohne Hinweise und Links; installiert wird auch dann nur ein Zip mit gültiger Signatur. Bauen (`scripts/release.sh`) und Veröffentlichen (`scripts/publish.sh`) sind zwei Befehle, damit sich jede Version vorher ausprobieren lässt.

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

   Derselbe Schlüssel signiert Zip und Feed. Danach den **geheimen** Schlüssel sichern: mit `generate_keys --account amiscara-annotate -x <datei>` in eine Datei außerhalb des Repos schreiben, in den Passwortmanager legen, Datei löschen. Geht er verloren, nehmen installierte Apps keine Updates mehr an. Auf einem anderen Mac kommt er mit `generate_keys --account amiscara-annotate -f <datei>` in den Schlüsselbund, danach die Datei löschen.
2. **Zugang zur Notarisierung hinterlegen.** `notarytool` fragt nach der Apple-ID und einem App-spezifischen Passwort (account.apple.com):

   ```sh
   xcrun notarytool store-credentials AmiscaraAnnotate --team-id 7N2W4T6UPV
   ```

   Gibt es auf dem Mac schon ein Profil desselben Teams, reicht `NOTARY_PROFILE=<name>` vor `scripts/release.sh`. Statt eines Profils gehen auch `APPLE_API_KEY_PATH`, `APPLE_API_KEY_ID` und `APPLE_API_ISSUER_ID`, immer alle drei.
3. **Repo öffentlich lassen.** Das ist es bereits (GitHub, „Settings“ › „General“ › „Danger Zone“). Aus einem privaten Repo lädt keine installierte App; `scripts/publish.sh` prüft das und bricht sonst ab. „Immutable releases“ muss in den Einstellungen des Repos aus bleiben, weil der Feed mit jeder Version ersetzt wird.

Dazu gehört das Zertifikat „Developer ID Application“ des Teams im Anmelde-Schlüsselbund.

4. **Webseiten freigeben und veröffentlichen,** siehe Abschnitt „Webseiten“. Die App verlinkt auf Datenschutz und Hilfe, deshalb bricht `scripts/release.sh` vorher ab.

## Webseiten

`site/` enthält Startseite, Datenschutzerklärung und Support-Seite auf Deutsch, ohne Skripte und ohne Inhalte von anderen Adressen. Sie erscheinen über GitHub Pages dieses Repos unter `https://toolwerk.github.io/amiscara-annotate/`.

> **Die Texte sind Entwürfe.** Sie sind weder freigegeben noch rechtlich geprüft und keine Rechtsberatung. Freigeben und veröffentlichen kann sie nur der Herausgeber. Solange ein Platzhalter `__…__` in `site/` steht, brechen `scripts/publish-site.sh` und `scripts/release.sh` ab.

1. **Angaben eintragen und Texte freigeben, per PR.** Alles davon wird öffentlich und bleibt in der Historie des Repos:

   | Platzhalter | Angabe |
   |---|---|
   | `__VERANTWORTLICHER__` | Name des Verantwortlichen nach DSGVO |
   | `__VERANTWORTLICHER_KONTAKT__` | Kontaktadresse, eine E-Mail-Adresse genügt hier: Die Anschrift steht nur im verlinkten Impressum |
   | `__SUPPORT_EMAIL__` | E-Mail-Adresse für Fragen und Fehler |
   | `__IMPRESSUM_URL__` | Adresse des bestehenden Impressums; es muss die Anschrift nennen und auch für diese App gelten |
   | `__STAND__` | Datum der Freigabe |
   | `__ENTWURF__` | Kommentar oben in jeder Seite, nach der Freigabe löschen |

   Im selben PR in `apps/AmiscaraAnnotate/project.yml` bei `AmiscaraSiteURL` statt `__SITE_URL__` die Adresse `https://toolwerk.github.io/amiscara-annotate/` eintragen. Bis dahin zeigt die App unter „Über“ keine Links auf die Seiten.
2. **Veröffentlichen:** auf dem Stand von `main` `scripts/publish-site.sh` starten. Es zeigt den Unterschied, fragt nach und legt den Inhalt von `site/` in den Branch `gh-pages`.
3. **Einmal GitHub Pages einschalten:** „Settings“ › „Pages“ › „Deploy from a branch“, Branch `gh-pages`, Ordner `/ (root)`.
4. **Prüfen:** beide Seiten und das Impressum ohne Anmeldung im Browser öffnen, dann „Datenschutz“ und „Hilfe und Kontakt“ in der App.

Vor jedem Release vergleicht `scripts/release.sh` die veröffentlichten Seiten mit `site/`. Ändert sich, was die App überträgt oder speichert, gehören `site/datenschutz.html`, das [Datenkonzept](datenkonzept.md), Abschnitt 13, und die Angaben unten in denselben PR. Nach jeder Änderung am Text gilt eine neue Freigabe mit neuem Stand.

## Eine Version veröffentlichen

1. **Vorbereiten, per PR:**
   - Version in `MARKETING_VERSION` (`apps/AmiscaraAnnotate/project.yml`) und `version` (`Cargo.toml`, danach `cargo check` für `Cargo.lock`) gleich setzen, die erste ist `0.1.0`.
   - `scripts/bump-build.sh` zählt die Build-Nummer hoch. Sparkle vergleicht nur sie, jede Version braucht deshalb eine höhere. Bei der allerersten kann sie bleiben, außer sie liegt schon aus einem anderen Commit bei TestFlight.
   - `docs/versionshinweise/<version>.md`: kurze Hinweise für Nutzer in Markdown, ohne Nummern von Issues. Sie stehen im Fenster des Updates und am Release.
   - `scripts/bench.sh --bericht` trägt die Messwerte in `docs/messwerte.md` ein.
   - `CHANGELOG.md`: „Unreleased“ zur Version machen.
2. **Bauen:** auf dem Stand von `main` `scripts/release.sh` starten. Es lädt die App zur Notarisierung zu Apple hoch und wartet auf das Ergebnis. Am Ende signiert es Zip und Feed; der Mac fragt dabei nach dem Zugriff auf den Schlüssel `amiscara-annotate` im Schlüsselbund, jeweils „Erlauben“ wählen, nicht „Immer erlauben“: Sonst könnte jedes Programm dieses Benutzers den geheimen Schlüssel ohne Rückfrage lesen.
3. **Ausprobieren:** die App aus `target/release-app/export/` öffnen, oder gleich mit `scripts/release.sh --install` nach `/Applications` bauen. Vor dem ersten Wechsel von einer Testversion den Datenordner `~/Library/Application Support/net.staude.amiscara.annotate` sichern: Die Testversion ist anders signiert, der Mac kann einmal neu nach Ordnern und gemerkten Passwörtern fragen.
4. **Veröffentlichen:** `scripts/publish.sh`, zur Bestätigung die Version eintippen. Vorher prüft es die Signatur des Feeds mit dem Schlüssel aus dem Schlüsselbund, auch hier kann der Mac nach dem Zugriff fragen; wird er abgelehnt, bricht es ab, und ein neuer Start mit „Erlauben“ genügt. `target/release-app/appcast.xml` nie von Hand ändern: Jede Änderung macht die Signatur ungültig, dann hilft nur ein neuer Lauf von `scripts/release.sh`. Bricht `scripts/publish.sh` beim Veröffentlichen ab, dasselbe auf demselben Commit erneut starten, auch wenn `main` inzwischen weiter ist: Was schon da ist, bleibt.
5. **Prüfen:** das Zip vom Release im Browser laden und öffnen; in einer älteren Version „Nach Updates suchen…“ wählen.

## iPad über TestFlight

Die iPad-App kommt über TestFlight, nur an interne Tester. `scripts/testflight.sh` baut, prüft und lädt nach einer Rückfrage hoch. Die Versionen sind fest als intern markiert (`scripts/ExportOptions-TestFlight.plist`): Apple prüft sie nicht vorab, dafür gehen sie weder an externe Tester noch in den App Store, dafür wird neu gebaut (#98). Mac und iPad teilen sich Version und Build-Nummer, damit jeder Fehlerbericht zu einem Stand passt.

### Einmal einrichten

Das kann nur der Nutzer mit seinem Apple-Konto, als Account Holder oder Admin.

1. **App-ID:** unter [developer.apple.com](https://developer.apple.com/account/resources/identifiers/list) nachsehen, ob es `net.staude.amiscara.annotate` gibt, sonst anlegen („Identifiers“ › „+“ › „App IDs“ › „App“, „Explicit“, ohne zusätzliche Capabilities).
2. **App-Eintrag:** in [App Store Connect](https://appstoreconnect.apple.com) offene Verträge unter „Business“ annehmen, dann „Apps“ › „+“ › „New App“: Plattform iOS, Name „Amiscara Annotate“, Sprache Deutsch, die App-ID aus Schritt 1, eine frei gewählte SKU (z. B. `amiscara-annotate`), voller Zugriff.
3. **iPad-App auf dem Mac abschalten,** weil es eine eigene Mac-App gibt: App › „Pricing and Availability“ › „iPhone and iPad Apps on Apple Silicon Mac“, Haken bei „Make this app available“ weg, sichern.
4. **Konto in Xcode:** „Settings“ › „Apple Accounts“, mit der Apple-ID anmelden, die zum Team `7N2W4T6UPV` gehört. Stattdessen geht ein Team-Schlüssel für die App Store Connect API mit `APPLE_API_KEY_PATH`, `APPLE_API_KEY_ID` und `APPLE_API_ISSUER_ID`, immer alle drei. Welche Rolle er zum Anlegen des Profils braucht, sagt Apple nicht eindeutig, deshalb ist das Konto in Xcode der Hauptweg.
5. **Testgruppe:** App › „TestFlight“ › „+“ neben „Internal Testing“, Name frei, „Enable automatic distribution“ anhaken. Dann sich selbst mit „Invite Testers“ eintragen. Interne Tester müssen Nutzer in App Store Connect sein.

Dazu gehört das Zertifikat „Apple Distribution“ des Teams im Anmelde-Schlüsselbund. Privacy Policy URL, Webseiten und Händlerstatus (Abschnitt „Store-Formalien“) braucht erst der App Store.

### Einen Build hochladen

1. Jeder Upload braucht eine neue Build-Nummer: `scripts/bump-build.sh`, per PR einchecken. Beim allerersten kann sie bleiben, außer die Mac-App trägt sie schon aus einem anderen Commit.
2. Auf dem Stand von `main` `scripts/testflight.sh` starten. Es prüft das Archiv und zeigt Version, Build und Commit. Erst nach dem Eintippen der Build-Nummer geht etwas an Apple; Xcode legt dabei das Profil für den Store an, falls es fehlt.
3. Den lokalen Tag `testflight-<version>-<build>` mit dem gezeigten Befehl sichern. An ihm erkennt das Skript verbrauchte Nummern.
4. Auf die E-Mail von Apple warten, meist nach einigen Minuten. Danach steht der Build unter „TestFlight“ und geht von selbst an die Gruppe.
5. Auf dem iPad die Einladung annehmen und in der App TestFlight installieren. „Einstellungen“ › „Über“ zeigt Version und Build.

Ein Build läuft 90 Tage, danach startet er nicht mehr. Vorher einen neuen hochladen; die Daten der App bleiben beim Aktualisieren erhalten.

### Wechsel von der Version per Kabel

Die Version aus Xcode **nicht löschen**, sonst geht auch ihr Ordner verloren. Vorher in der Dateien-App den Ordner „Auf meinem iPad“ › „Amiscara Annotate“ an einen anderen Ort kopieren, etwa nach iCloud Drive. Dann aus TestFlight darüber installieren: Kennung und Team sind gleich, die Daten bleiben.

### Wenn es hakt

- **Hochladen gescheitert:** Der Grund steht in `target/testflight/upload.log`. Fehlt der App-Eintrag, Schritt 2 der Einrichtung nachholen. Fehlt das Konto oder das Profil, die Anmeldung in Xcode prüfen. Kam nichts bei Apple an, bleibt die Build-Nummer frei.
- **Das Archiv lässt sich nicht signieren:** Es braucht das Entwicklungsprofil, mit dem Xcode die App per Kabel installiert. In Xcode einmal für das iPad bauen, dann erneut starten.
- **E-Mail mit `ITMS-…`:** Der Build ist angekommen, aber Apple beanstandet etwas. „Error“ heißt abgelehnt, „Warning“ ist nur ein Hinweis. `ITMS-91053` und verwandte betreffen das Privacy Manifest (Abschnitt „Store-Formalien“). Nach der Korrektur mit neuer Build-Nummer hochladen.
- **Hinweis auf fehlende Symbole (dSYM) für `pdfium.framework`:** kein Fehler, für PDFium gibt es keine Symboldatei.

## Was die Skripte tun

- **`scripts/release.sh`** prüft zuerst und baut erst dann: Zertifikat, Anmeldung bei `notarytool`, Schlüssel eingetragen, Webseiten ohne Platzhalter und in diesem Stand veröffentlicht, sauberer Arbeitsordner (auch keine neuen Dateien), gleiche Version in `Cargo.toml`, Tag `v<version>` noch frei, Build höher als der im Feed und in jedem Tag `v…` und nicht aus einem anderen Commit bei TestFlight, Hinweise und Messwerte vorhanden, `scripts/licenses.sh --check`. Danach Kern im Release-Profil, Abgleich von Sparkle mit dem festgehaltenen Commit (`sparkle_commit` in `scripts/apple-common.sh`), Archiv und Export mit Developer ID, Suche nach Pfaden aus dem Benutzerordner in allen Dateien der App (sie verrieten den Benutzernamen, `scripts/build-ffi.sh` ersetzt ihn im Release durch `~`), Prüfung jeder ausführbaren Datei und Bibliothek im Bundle (Team, Zeitstempel, gehärtete Laufzeit, arm64 und x86_64) und der Angaben für Apple (`tools/privacy/check.py`), Notarisierung, geheftetes Ticket, `spctl`, Zip und Feed. Lehnt Apple ab, steht der Grund in `target/release-app/notarize-log.json`.
- **`scripts/release.sh --skip-notarize`** ist der Probelauf: Er braucht nur das Zertifikat, lädt nichts zu Apple hoch und schreibt keinen Feed. Das Zip endet auf `-unnotarized` und ist nicht zum Weitergeben.
- **`scripts/sparkle-feed.sh`** signiert das Zip, schreibt `appcast.xml` mit genau dieser Version und signiert danach den Feed mit `sign_update` (die Signatur steht als Kommentar am Ende der Datei), beides mit Prüfung. Vorher vergleicht es den Schlüssel im Schlüsselbund mit `SUPublicEDKey`.
- **`scripts/publish.sh`** verlangt, dass das Repo öffentlich ist, der Arbeitsordner sauber und gleich `origin/main` (nach einem Abbruch reicht der getaggte Commit), das Zip aus genau diesem Commit gebaut und notarisiert ist und der Feed mit dem Schlüssel im Schlüsselbund signiert (`sign_update --verify`, der Schlüssel muss zu `SUPublicEDKey` passen). Es signiert selbst nichts. Reihenfolge: Tag, Release `v<version>` mit Zip und Feed, Probe-Download ohne Anmeldung, zuletzt der Feed im Release `updates`. Erst damit sehen installierte Apps die Version. Ein veröffentlichtes Zip ersetzt es nie.
- **`scripts/publish-site.sh`** veröffentlicht `site/` (Abschnitt „Webseiten“).
- **`scripts/testflight.sh`** prüft vor dem Bau: sauberer Arbeitsordner gleich `origin/main`, gleiche Version in `Cargo.toml`, Build noch nicht hochgeladen und nicht aus einem anderen Commit für den Mac vergeben, Zertifikat, `scripts/licenses.sh --check`. Danach Kern im Release-Profil, Archiv für das iPad und dessen Prüfung: Kennung, Version und Build, nur iPad, iPadOS 18.0 in App und PDFium, Privacy Manifest in beiden samt `tools/privacy/check.py`, Angabe zur Verschlüsselung, kein Sparkle, keine Pfade aus dem Benutzerordner. Ergebnis in `target/testflight`, das jeder Lauf leert. Die Symboldateien (dSYM) gehen für lesbare Absturzberichte mit an Apple; darin stehen Pfade dieses Macs, Tester bekommen sie nicht.
- **`scripts/testflight.sh --nur-archiv`** ist der Probelauf: baut und prüft ohne Signatur, Zertifikat und Apple, auch mit Änderungen im Arbeitsordner.
- **Tests:** `tools/release/test_release.py` (in `scripts/check.sh`) prüft den Feed, die Webseiten und den Ablauf von `release.sh`, `publish.sh`, `publish-site.sh`, `testflight.sh` und `bump-build.sh` mit Attrappen statt GitHub, Apple und Schlüsselbund.

`target/release-app` leert jeder Lauf. Wer Absturzberichte einer Version auflösen will, hebt `AmiscaraAnnotate.xcarchive` daraus auf.

## Store-Formalien

Angaben für die iPad-App in App Store Connect. Eintragen kann sie nur der Account Holder oder ein Admin; Stand der Regeln von Apple: Dezember 2026.

| Stelle | Angabe | Stand |
|---|---|---|
| Privacy Policy URL | `https://toolwerk.github.io/amiscara-annotate/datenschutz.html` | erst nach der Freigabe |
| Support URL | `https://toolwerk.github.io/amiscara-annotate/support.html` | erst nach der Freigabe |
| App Privacy | „Data Not Collected“ (Keine Daten erfasst): Die iPad-App sendet selbst nichts an den Herausgeber oder an Dritte in seinem Auftrag | entschieden |
| Verschlüsselung | steht im Build, siehe unten | entschieden, Frankreich offen |
| Händlerstatus nach DSA | **offen** | entscheidet der Herausgeber vor der Einreichung (#98) |

**Händlerstatus:** Der Digital Services Act verlangt für den Vertrieb in der EU die Angabe, ob der Anbieter Händler ist. Apple prüft die Einschätzung nicht, sie ist Sache des Herausgebers. Als Händler stehen Kontaktdaten auf der Seite der App im Store, sonst ein Hinweis, dass das Verbraucherrecht der EU für Verträge mit dem Anbieter nicht gilt. Der Status gilt für das Konto und lässt sich je App abweichend setzen: „Apps“ › App › „App Compliance“ › „Digital Services Act“. Dieses Repo nimmt keine der beiden Antworten vorweg.

### Verschlüsselung

`ITSAppUsesNonExemptEncryption` steht in `project.yml` auf `false`, damit App Store Connect nicht bei jedem Build fragt. Grund:

- PDFium öffnet passwortgeschützte PDFs mit den Verfahren des PDF-Standards (RC4, AES). Beim Einbetten bringt `lopdf` AES als Bibliothek mit.
- Die App schreibt keine verschlüsselten PDFs, verschlüsselt keine Daten des Nutzers und enthält keine eigenen Verfahren.
- Updates der Mac-App laufen über HTTPS von macOS, Sparkle prüft Signaturen. Die iPad-App baut keine eigenen Verbindungen auf.

**Offen für Frankreich:** RC4 und AES kommen nicht aus dem Betriebssystem. Für übliche Verfahren außerhalb des Betriebssystems verlangt [Apple](https://developer.apple.com/help/app-store-connect/reference/app-information/export-compliance-documentation-for-encryption) beim Vertrieb im App Store in Frankreich eine französische Erklärung. Vor #98 klären: Erklärung abgeben oder Frankreich auslassen.

### Privacy Manifest

`PrivacyInfo.xcprivacy` nennt Apple den Grund für Aufrufe, mit denen sich Geräte wiedererkennen ließen. Das Manifest der App gilt nicht für Bibliotheken darin, PDFium hat deshalb ein eigenes (`third_party/pdfium/PrivacyInfo.xcprivacy`, eingelegt von `scripts/fetch-pdfium.sh`). Beide geben kein Tracking und keine erfassten Daten an.

| Bundle | Kategorie | Grund | Wofür |
|---|---|---|---|
| App | Dateidatum | `C617.1` | Dateien im eigenen Datenordner und Cache |
| App | Dateidatum | `3B52.1` | geänderte PDFs und Begleitdaten in Ordnern, die der Nutzer gewählt hat |
| App | Dateidatum | `DDA9.1` | Spalte „Geändert“ in der Bibliothek |
| App | UserDefaults | `CA92.1` | eigene Einstellungen |
| App | Speicherplatz | `E174.1` | `statfs`, `fstatfs` und `fstatvfs` im Kern, vor allem in SQLite, das daran die Art des Dateisystems erkennt. Einen genau passenden Grund führt Apple nicht, dieser liegt am nächsten; die App fragt den freien Platz nicht selbst ab |
| PDFium | Dateidatum | `C617.1`, `3B52.1` | `stat` und `fstat` beim Öffnen von PDFs |

`tools/privacy/check.py` (in `scripts/check.sh` für Mac und iPad, in `scripts/release.sh` und `scripts/testflight.sh` für die fertige App) sucht in allen Programmen des Bundles nach diesen Aufrufen und bricht ab, wenn einer nicht angegeben ist. Dann einen [Grund von Apple](https://developer.apple.com/documentation/bundleresources/app-privacy-configuration/nsprivacyaccessedapitypes/nsprivacyaccessedapitype) wählen, der wirklich zutrifft, und hier eintragen. Ob Apple das Manifest annimmt, zeigt erst das Hochladen (#57).

**Nur auf dem Mac:** Apple [verlangt](https://developer.apple.com/documentation/bundleresources/describing-use-of-required-reason-api) die Gründe für iOS, iPadOS, tvOS, visionOS und watchOS und nennt macOS dort nicht. Sparkle steckt nur in der Mac-App und bringt kein Manifest mit; seine Aufrufe (Dateidatum, Startzeit, Speicherplatz, UserDefaults) stehen deshalb als Ausnahme in `check.py`, ebenso `systemUptime` der App. Kommt in Sparkle eine andere Kategorie dazu oder landet es in der iPad-App, schlägt die Prüfung fehl.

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

1. Den Feed der vorigen Version wieder einsetzen, unverändert: Er ist signiert, jede Änderung machte ihn für die Apps ungültig. Bei der allerersten Version gibt es keinen, dann den Feed entfernen: `gh release delete-asset updates appcast.xml -R toolwerk/amiscara-annotate`.
2. Das fehlerhafte Release zum Entwurf machen, sein Zip ist dann nicht mehr zu laden, und „Latest“ auf die vorige Version setzen. Der Tag bleibt.
3. Eine korrigierte Version mit neuer Nummer und höherem Build veröffentlichen. Nur so kommen auch die weiter, die die fehlerhafte schon haben.

Schritt 1 und 2 mit voriger Version:

```sh
gh release download v<vorige version> -R toolwerk/amiscara-annotate -p appcast.xml -D target/zurueck --clobber &&
  gh release upload updates target/zurueck/appcast.xml -R toolwerk/amiscara-annotate --clobber &&
  gh release edit v<fehlerhafte version> -R toolwerk/amiscara-annotate --draft &&
  gh release edit v<vorige version> -R toolwerk/amiscara-annotate --latest
```
