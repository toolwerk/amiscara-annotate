# App-Icon

Gewählt am 2026-11-20: Entwurf D. Drei gestaffelte Glasfenster wie bei Amiscara Edit und Connect, das vordere als Seite mit Eselsohr. Eine Zeile ist orange markiert, der Text darauf dunkel. Oben rechts der orange Punkt der Familie.

## Erzeugen

```bash
scripts/icon.sh              # alle Formate
scripts/icon.sh --konzepte   # nur die Entwürfe a bis d, Übersicht und Logo in konzepte/
```

Voraussetzungen: `python3`, `rsvg-convert` (`brew install librsvg`), `npx` (Node) und Xcode ab Version 26 (liefert `ictool` im Icon Composer). Fehlt etwas, nennt das Skript es mit der Installation. Es lädt `@tauri-apps/cli` in der im Skript festgelegten Version über `npx` und braucht dafür Netz oder das Paket im Cache von npm, deshalb ist es nicht Teil von `scripts/check.sh`.

Die Ausgabe ist deterministisch. Ein zweiter Lauf ändert keine `.svg`- und `.json`-Datei. Die PNG-, `.icns`- und `.ico`-Dateien können in Metadaten abweichen.

## Ausgaben

| Pfad | Inhalt | Einbau |
|---|---|---|
| `apple/AppIcon.icon` | Icon-Composer-Dokument mit hellem und dunklem Aussehen, das getönte leitet das System ab | App für Mac und iPad: `apps/AmiscaraAnnotate/project.yml` (`sources` und `ASSETCATALOG_COMPILER_APPICON_NAME`) |
| `desktop/` | `icon.png`, `32x32.png`, `64x64.png`, `128x128.png`, `128x128@2x.png`, `icon.icns`, `icon.ico` | Desktop-Hülle für Windows und Linux (V2), noch nicht eingebunden |
| `../../site/icon.png` | Kopie von `desktop/icon.png` | Webseiten der App (`docs/release.md`, Abschnitt „Webseiten“) |
| `layers/` | die acht Ebenen als SVG (weiß, transparent) | Abbild der Ebenen in `AppIcon.icon` |
| `icon.svg` | flaches Icon, dunkle Fassung | Quelle für `desktop/` |
| `konzepte/` | die Entwürfe a bis d (hell, dunkel, einfarbig), Übersicht und Logo | Auswahl |
| `preview-*.png` | Vorschauen in Größen, groß und als Mac-Icon (hell, dunkel, getönt) | Ansicht |

Xcode übersetzt `AppIcon.icon` beim Bauen. Für macOS 15 und iPadOS 18 legt es dabei flache Bilder ins Bundle (`AppIcon.icns` auf dem Mac, `AppIcon*.png` auf dem iPad), neuere Systeme zeichnen die Ebenen selbst.

Die einzelnen Dateien `icon.png`, `icon.icns` und `icon.ico` in `desktop/` bleiben bei der dunklen Fassung, das Icon-Composer-Dokument behält helles und dunkles Aussehen (entschieden am 2026-12-01).

## Farben

| Rolle | Hell | Dunkel |
|---|---|---|
| Grund (Verlauf) | `#E6F4F3` bis `#BFE3E0` | `#0D2B2C` bis `#051516` |
| Fenster hinten | `#0C6B66`, 30 % | `#3AA6A0`, 22 % |
| Fenster Mitte | `#3AA6A0`, 45 % | `#3AA6A0`, 34 % |
| Seite vorn | `#0C6B66`, 92 % | `#1F8C86`, 92 % |
| Symbol | `#FFFFFF` | `#F2FBFA` |
| Marker und Punkt | `#FF9500` | `#FF9F0A` |

Der Text auf der markierten Zeile hat die Farbe der Seite vorn ohne deren Deckkraft, das Eselsohr die Farbe des Symbols mit 55 %.

## Ändern

Die Quelle ist `build.py`. Wer das Icon in Icon Composer anpasst, zieht die Änderung in `build.py` nach, sonst überschreibt der nächste Lauf sie. Die Ebenen gibt es nur für den gewählten Entwurf d; ein anderer Entwurf braucht eigene Ebenen in `ebenen()`.
