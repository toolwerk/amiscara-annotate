# App-Icon

Gewählt am 2026-11-20: Entwurf D. Drei gestaffelte Glasfenster wie bei Amiscara Edit und Connect, das vordere als Seite mit Eselsohr. Eine Zeile ist orange markiert, der Text darauf dunkel. Oben rechts der orange Punkt der Familie.

## Erzeugen

```bash
python3 build.py
```

Schreibt alle Entwürfe a bis d (dunkel, hell, einfarbig), `overview.svg` und `logo.svg` nach `konzepte/`. PNG-Vorschauen mit `rsvg-convert` (`brew install librsvg`).

Noch offen: Ebenen für Icon Composer, `.icns` und `.ico` wie bei Amiscara Edit (`design/icon/build.py` dort als Vorlage), sobald das Repo steht.

## Farben

| Rolle | Hell | Dunkel |
|---|---|---|
| Grund (Verlauf) | `#E6F4F3` bis `#BFE3E0` | `#0D2B2C` bis `#051516` |
| Fenster hinten | `#0C6B66`, 30 % | `#3AA6A0`, 22 % |
| Fenster Mitte | `#3AA6A0`, 45 % | `#3AA6A0`, 34 % |
| Seite vorn | `#0C6B66`, 92 % | `#1F8C86`, 92 % |
| Symbol | `#FFFFFF` | `#F2FBFA` |
| Marker und Punkt | `#FF9500` | `#FF9F0A` |
