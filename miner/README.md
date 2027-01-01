# miner – der Miner der Box (GPU, Scrypt)

Läuft auf der Box unter `/state/build/alpine/work/mergemine` (im Bau-Chroot `/work/mergemine`), das GPU-Programm und
`ltcblk.py`, `libb3.so` daneben in `/work/ltcmine`. Geschaltet und eingestellt wird er im Admin, Reiter „Miner“.

| Datei | Wofür |
|---|---|
| `switch.sh`, `wahl.sh`, `run.sh`, `stop.sh` | Wächter (root): liest Schalter und Auswahl, startet und stoppt den Miner als uid 1016 |
| `mine.py` | Aufruf `mine.py Q <Hauptziel> <Mitfahrer>` |
| `kot.py` | Hauptziel Kotia (ohne Mitfahrer) |
| `ltc.py` | Hauptziel Litecoin Testnet oder Litecoin, mit Mitfahrern |
| `tpep.py`, `riders.py`, `txpool.py`, `pays.py`, `probe_net.py` | Mitfahrer: Pepecoin Testnet; Pepecoin, Dogecoin |
| `lib.py`, `mwblk.py`, `net.py`, `addr.py`, `pay.py`, `gpu.py`, `stand.py` | Blöcke bauen und prüfen, MWEB, Verbindungen, Adressen, GPU, Stand |
| `test_miner.py` | Prüfung an echten Blöcken (fragt nur unsere Knoten, sendet nichts) |

Die Auszahlungsadressen stehen nur auf der Box (`auszahlung`, Muster: `auszahlung.muster`).
