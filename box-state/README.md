# box-state – was auf der Box unter /state liegt und mitlaeuft

Stand 2026-12-20, genau so wie es live auf der Box laeuft (nur Skripte, Einstellungen und Webseiten,
keine Daten, keine Schluessel, keine Konten):

| Hier | Auf der Box | Wofuer |
|---|---|---|
| chaind-ng/start, chains.list | /state/chaind-ng/ | Start von chaind (S64chaind), welche Ketten laufen |
| arcnode/start | /state/arcnode/ | Start von arcnode (abgeschaltet seit 2026-12-19) |
| lentd/start | /state/lentd/ | Start von lentd (geliehene Ketten mit eigenem Index aus Coins + TX, zuerst Pepecoin, seit 2026-12-23; Dienst S66lentd) |
| arcledger/start | /state/arcledger/ | Start von arcledger (Ledger der Arcade fuer tPEP und tARC, seit 2026-12-22; Dienst S65arcledger) |
| omniexplorer/start | /state/omniexplorer/ | Start von omniexplorer (Omni-Explorer unter liteworlds.quest/omni-explorer, seit 2026-12-24; Dienst S66omniexplorer; Programm: omniexplorer/, Seite: admin/web/omni-explorer) |
| ordexplorer/start | /state/ordexplorer/ | Start von ordexplorer (Ordinals-Explorer unter liteworlds.quest/ord-explorer, seit 2026-12-24; Dienst S66ordexplorer; Programm: ordexplorer/, Seite: admin/web/ord-explorer) |
| mbexplorer/start | /state/mbexplorer/ | Start von mbexplorer (MoonBrix-Explorer unter liteworlds.quest/moonbrix-explorer, seit 2026-12-25; Dienst S66mbexplorer; Programm: mbexplorer/, Seite: admin/web/moonbrix-explorer) |
| lwq/lwq-house | /state/lwq/ | Start des LWQ-Hauses (S68lwq); das Spiel selbst: Repo LiteWorldsQuest_RPG |
| web/Caddyfile | /state/web/ | Webserver (Arcade, Admin, Monitor) |
| web/monitor/ | /state/web/monitor/ | Monitor-Seite, wie sie ausgeliefert wird |
| update/monos-hook.sh | /state/update/ | Umbenennung ArcadeOS -> monOS beim Image-Bau (box-update.sh --hook) |

Admin-Panel und Arcade-Seite (/state/web/admin, /state/web/sites/arcade.liteworlds.quest) liegen in admin/web/static und
admin/web/arcade. Die Programme: chaind/ (live chaind bf579f8 = Fixes B-01, B-02, B-04: Kotia-Schluessel bei kotsign), admin/ (monos-admin ae9b663 = Fixes A-01..A-04, B-05, Binary 67c4a3b9), meshd/ (Fixes A-M01/A-M03, Binary 2d33d318). Stand 2026-12-21 01:2x: Stufe 3 (Firewall, kotsign, Update-Kette, Logs) im Image +haertung3 (Slot B, Neustart ausstehend).
