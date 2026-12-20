# box-state – was auf der Box unter /state liegt und mitlaeuft

Stand 2026-12-20, genau so wie es live auf der Box laeuft (nur Skripte, Einstellungen und Webseiten,
keine Daten, keine Schluessel, keine Konten):

| Hier | Auf der Box | Wofuer |
|---|---|---|
| chaind-ng/start, chains.list | /state/chaind-ng/ | Start von chaind (S64chaind), welche Ketten laufen |
| arcnode/start | /state/arcnode/ | Start von arcnode (abgeschaltet seit 2026-12-19) |
| lwq/lwq-house | /state/lwq/ | Start des LWQ-Hauses (S68lwq); das Spiel selbst: Repo LiteWorldsQuest_RPG |
| web/Caddyfile | /state/web/ | Webserver (Arcade, Admin, Monitor) |
| web/monitor/ | /state/web/monitor/ | Monitor-Seite, wie sie ausgeliefert wird |
| update/monos-hook.sh | /state/update/ | Umbenennung ArcadeOS -> monOS beim Image-Bau (box-update.sh --hook) |

Admin-Panel und Arcade-Seite (/state/web/admin, /state/web/sites/arcade.liteworlds.quest) liegen in admin/web/static und
admin/web/arcade. Die Programme: chaind/ (live chaind b728f90 = Fixes B-01 + B-02), admin/ (monos-admin 10522ed = Fixes A-01..A-04, Binary b2c1779c), meshd/ (Fixes A-M01/A-M03, Binary 2d33d318). Stand 2026-12-20 23:5x: admin, admin-supervise, meshd-supervise und meshd laufen bis zum naechsten OS-Update per Bind-Mount.
