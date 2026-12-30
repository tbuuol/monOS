# Der Desktop am Bildschirm der Box (monos-desk)

Schlicht, nur mit der Tastatur, nur die Grundfunktionen (Nutzer 2026-12-30). Kein Browser, keine Maus, kein Netz-Zugang.

| Taste | |
|---|---|
| `1` bis `6` | Bereich: Übersicht, Ketten, Dienste, Netz, Protokoll, System |
| Pfeile, `Enter` | wählen, ändern (vor jedem Schalten kommt eine Rückfrage) |
| `Esc` oder `←` | zurück |
| `?` | Hilfe |

- **Größe:** die Schrift kommt aus der eigenen Auflösung des Bildschirms: normal passen immer mindestens 24 Zeilen und 44
  Zeichen, auf schmalen Bildschirmen stehen die Bereiche oben. Umstecken geht im Betrieb. Ohne Grafiktreiber (DRM)
  läuft es auf `/dev/fb0` in der Auflösung vom Start.
- **Sprache:** Englisch ab Werk, dazu Deutsch, Spanisch, Russisch, Chinesisch (System, Zeile „Language“). Tastatur ab
  Werk US. Gemerkt wird beides in `/state/desk/conf` (`sprache=`, `schrift=`, `tastatur=`). Neue Texte: im Quelltext auf
  Deutsch mit `t("…")`, die Übersetzungen in `desk/src/sprache.rs`; die Tests finden jede Lücke. Nach neuen chinesischen
  Zeichen `desk/schrift/bauen.sh` laufen lassen. Die Admin-Seite macht es genauso: `admin/web/static/sprachen.js`,
  Prüfung `node admin/web/pruef-sprachen.mjs`.
- **PIN (freiwillig):** ab Werk aus, dann kann jeder an der Tastatur schalten. Gesetzt wird sie vor dem Schalten und vor
  dem Protokoll gefragt und gilt 5 Minuten; nach fünf falschen Versuchen ist eine Minute Pause. Sie liegt nur als
  scrypt-Wert in `/state/desk/pin`. Vergessen: diese Datei per SSH löschen.
- **Zwei Prozesse:** die Anzeige läuft ohne Rechte (uid 1037), der Helfer als root kennt nur eine feste Liste
  (`desk/src/helfer.rs`). Von der Anzeige kommt nie ein Befehl oder ein Pfad. Jedes Schalten steht im `audit.log`.
- **Dienste:** aus heißt: Datei `disabled` im Ordner des Dienstes, er bleibt also nach einem Neustart aus.
  **Miner:** wie im Admin nur bis zum nächsten Neustart.
- **Ketten:** `Enter` öffnet die Auswahl, sie zeigt nur, was bei dieser Kette geht:

  | Kette | Auswahl |
  |---|---|
  | ARCADE | aus, lokal, geliehen |
  | Pepecoin, Dogecoin, DigiByte | aus, geliehen |
  | alle aus `chains.list` (Kotia, Litecoin, Bitcoin, Testnetze) | aus, lokal |

  Lokal bei chaind: die Zeile in `/state/chaind-ng/chains.list` verliert oder bekommt `#desk-aus# ` davor, chaind merkt
  es ohne Neustart. Lokal bei ARCADE: der Dienst arcnode. **Geliehen** schaltet der Admin, ihm gehört `chains.json`: der
  Helfer legt `{"doge": true}` nach `/run/monos/desk-borrow`, der Admin (`admin/src/share.rs`, `desk_loop`) nimmt sie nur
  von root, höchstens 60 Sekunden alt und nur für die Netze zum Leihen, danach räumt der Helfer sie weg. Läuft der Admin
  nicht, bleibt alles, wie es war. Die Daten einer Kette bleiben beim Ausschalten liegen. ARCADE nur geliehen: Coins
  gehen weiter, der Ledger (Namen, Token, Nachrichten, Tausch) braucht den eigenen Knoten und bleibt so lange stehen.
- **Wenn es hakt:** nach einem Absturz kommt für 30 Sekunden die alte Statusseite, nach dreien bleibt sie.
  Ganz abschalten: Datei `/state/desk/disabled`, dann `/etc/init.d/S99status restart`.
- **Nicht drin:** Konsole, Wallet, Schlüssel, Geld.

Prüfstand ohne Bildschirm: `monos-desk --probe WELT TTY 1600x900:BILD.ppm`, nur nachsehen: `monos-desk --pruefe`.
