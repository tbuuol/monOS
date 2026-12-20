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
admin/web/arcade. Die Programme: chaind/ (live chaind b81316a), admin/ (monos-admin 6daa12e = Sicherheits-Fix auf 7c6c8c4, bis zum naechsten OS-Update per Bind-Mount, ebenso monitor-collect und admin-supervise), meshd/.
