# Versionen von chaind

So wird gezählt:

- **1.3.1** – Fehlerbehebung oder Kleinigkeit
- **1.4.0** – neue Funktion oder neue Regel
- **2.0.0** – großer Umbruch, zum Beispiel wenn alles neu eingelesen werden muss

Jeder Stand, der live geht, bekommt eine neue Nummer. Sie steht in `Cargo.toml` (`[workspace.package]`), und zu jeder gehört ein Tag `chaind-v…`.

Die Nummern bis 1.2.0 sind am 01.01.2027 nachgetragen. Die Programme von damals melden sich selbst noch als 0.1.0 oder 0.2.0.
Bis 0.17.0 zählt die mittlere Nummer nur die großen Schritte, kleinere Neuerungen stehen bei der letzten Nummer.
Wo „Live seit“ fehlt, steht das Datum der Änderung. Änderungen an ARCADE und den Karten-Packs liegen zwar im selben Ordner,
gehören aber zu anderen Programmen und fehlen hier. „Programm“ sind die ersten acht Zeichen der SHA-256-Prüfsumme.
0.17.0 lief schon vor 0.16.3, kam aber erst danach ins Git.

## 1.3.0 – Bitcoin 32 und Litecoin 24, neue Kennung

Live seit 01.01.2027 · Programm `60e4c3ed`

**Bitcoin und Testnet: Regeln von Bitcoin Core 32.2 für wartende Transaktionen**

- Wer mehr zahlt, ersetzt eine wartende Transaktion, die dieselben Coins ausgibt.
- Bis zu 64 Transaktionen dürfen zusammenhängen, mit höchstens 101.000 vByte. Bisher waren es Ketten von 25.
- Ist der Mempool voll, geht zuerst, was als Letztes in einen Block käme.
- Transaktionen der Version 3 warten höchstens zu zweit (BIP 431).
- Protokoll **70017** mit der Nachricht `feature` (BIP 434)

**Litecoin: Regeln des Zweigs 24.x von Litecoin Core**

- MWEB: gesperrte Ausgabe, Sperrhöhe der Kernel und Auszahlungen werden geprüft.
- Mit `rules=check` kommen neue MWEB-Regeln für Blöcke ins Protokoll. Abgelehnt wird dadurch kein Block.

**Beide**

- Nur noch Transaktionen, die auch andere Knoten weiterleiten: bekannte Skripte, kein Staub, strenge Skriptregeln. Das Testnet von Litecoin prüft Ausgaben und Skriptarten nicht, wie das Original.
- Sperrzeiten zählen gegen die mittlere Zeit der letzten elf Blöcke (BIP 68 und BIP 113).

**Alle Ketten**

- Neue Kennung: `/monOS:<Version>(<Kette>:<Kettenversion>)/`. Die Version ist die von chaind.
- Kotia meldet Protokoll **70016** statt 70013, wie qKotia 2.0.29.
- `getnetworkinfo` nimmt seine Versionszahl aus der echten Version.

| Kette | bisher | neu |
|---|---|---|
| Kotia | `/arcade:1.0.0(Kotia:28.4.0 compatible)/` | `/monOS:1.3.0(kotia:2.0.29)/` |
| Litecoin und Testnet | `/arcade:1.0.0(LitecoinCore:0.21.5 compatible)/` | `/monOS:1.3.0(litecoin:24.0.1)/` |
| Bitcoin und Testnet | `/arcade:1.0.0(Satoshi:28.0.0 compatible)/` | `/monOS:1.3.0(bitcoin:32.2.0)/` |
| Pepecoin-Testnet | `/arcade:1.0.0/` | `/monOS:1.3.0(pepecoin:1.1.0)/` |

Kotia und Pepecoin behalten ihre Regeln.

Änderungen: [chaind-v1.2.0 … chaind-v1.3.0](https://github.com/tbuuol/monOS/compare/chaind-v1.2.0...chaind-v1.3.0)

## 1.2.0 – Gesendete Nachrichten lesbar

Live seit 01.01.2027 · Programm `5eeacb6b`

- Absender lesen ihre Kotia-Nachrichten auf jedem Gerät.

Änderungen: [2618f2d](https://github.com/tbuuol/monOS/commit/2618f2d)

## 1.1.0 – Swaps auf allen eigenen Ketten

Live seit 30.12.2026 · Programm `25133c15`

- Testnetz nur gegen Testnetz, Hauptnetz nur gegen Hauptnetz
- Faucet mit eigenen Töpfen für tLTC und tPEP.

Änderungen: [a70bb32](https://github.com/tbuuol/monOS/commit/a70bb32), [85a8e11](https://github.com/tbuuol/monOS/commit/85a8e11)

## 1.0.0 – Kotia-Regeln von v28

Live seit 29.12.2026 · Programm `f6e6da10`

- Alle Regeln von qKotia 28.4.0
- `Q...`-Adressen mit Unterschriften, die auch Quantencomputern standhalten
- SegWit, Taproot und `qkot1z...` starten, sobald die Staker zustimmen.

Änderungen: [b325152](https://github.com/tbuuol/monOS/commit/b325152)

## 0.17.0 – Volle Prüfung neuer Blöcke

Live seit 26.12.2026, letzter Teil 27.12.2026 · Programm `6a4d3adc`

- Kotia: jeder neue Block wird vom Kopf bis zum letzten Script geprüft
- Litecoin und Bitcoin: Prüfung zuschaltbar (`rules=`)
- Die Warteliste übersteht einen Neustart.

Änderungen: [c778940](https://github.com/tbuuol/monOS/commit/c778940)

## 0.16.3 – MoonBrix: Wallet-Nachweise

Live seit 29.12.2026 · Programm `37c5ce7b`

- Nachweise mit Adressen vom Bitcoin-Testnet gelten.

Änderungen: [4c0ba87](https://github.com/tbuuol/monOS/commit/4c0ba87)

## 0.16.2 – Antworten ohne Pause

Live seit 26.12.2026 · Programm `8c3ed659`

Änderungen: [94e6a8d](https://github.com/tbuuol/monOS/commit/94e6a8d)

## 0.16.1 – Kein Block über der Spitze

Live seit 26.12.2026 · Programm `0b7c8ca4`

- Index blieb nach einer Umordnung stehen, behoben.

Änderungen: [3158bc2](https://github.com/tbuuol/monOS/commit/3158bc2)

## 0.16.0 – MoonBrix: TLD-Preise laufen ab

Live seit 25.12.2026, letzter Teil 26.12.2026 · Programm `3b139605`

- Preise gelten ein Jahr, danach sind TLDs kostenlos
- OP_RETURN bis 420 Bytes auf Bitcoin
- Ein hängender Nachbar hält das Senden nicht mehr auf.

Änderungen: [5a85248](https://github.com/tbuuol/monOS/commit/5a85248), [1cac64f](https://github.com/tbuuol/monOS/commit/1cac64f), [9cd8782](https://github.com/tbuuol/monOS/commit/9cd8782)

## 0.15.1 – Warteliste

Live seit 25.12.2026 · Programm `4b873a30`

- Eine bestätigte Transaktion nimmt ihre Nachfolger nicht mehr mit heraus.

Änderungen: [491e5bb](https://github.com/tbuuol/monOS/commit/491e5bb)

## 0.15.0 – MoonBrix: NFTs und DEX

Live seit 25.12.2026 · Programm `68a00662`

- NFTs einzeln minten, auch als Bereich verschicken
- DEX mit mehreren Angeboten je Adresse
- Ordner und große Dateien.

Änderungen: [42db0b1](https://github.com/tbuuol/monOS/commit/42db0b1), [eb240b0](https://github.com/tbuuol/monOS/commit/eb240b0)

## 0.14.6 – MoonBrix: Ziel steht im Befehl

Live seit 25.12.2026 · Programm `0544a426`

- Übertragungen brauchen keine Zahlung an den Empfänger mehr
- Ein wartender Coin stört die Adressliste nicht mehr.

Änderungen: [9357984](https://github.com/tbuuol/monOS/commit/9357984), [03b58ba](https://github.com/tbuuol/monOS/commit/03b58ba)

## 0.14.5 – Schlanke Protokolle

Live seit 25.12.2026 · Programm `db19c5fc`

- Nur noch Anfang und aktueller Stand: auf Litecoin 263 MB statt 40 GB
- Eine Kette mit MWEB kommt nach Aus und An wieder.

Änderungen: [c4f273a](https://github.com/tbuuol/monOS/commit/c4f273a), [d717550](https://github.com/tbuuol/monOS/commit/d717550)

## 0.14.4 – Abfragen für den Ordinals-Explorer

Live seit 24.12.2026 · Programm `83e649c8`

Änderungen: [1bdbd64](https://github.com/tbuuol/monOS/commit/1bdbd64)

## 0.14.3 – MoonBrix: wartende Nachrichten

Live seit 24.12.2026 · Programm `7790aa9a`

- Nachrichten sind schon vor dem Block lesbar.

Änderungen: [10edcb1](https://github.com/tbuuol/monOS/commit/10edcb1)

## 0.14.2 – Mindestgebühr je Kette

Live seit 24.12.2026 · Programm `eedbbe6e`

- Jede Kette nennt ihre eigene Mindestgebühr.

Änderungen: [cf2b9dc](https://github.com/tbuuol/monOS/commit/cf2b9dc)

## 0.14.1 – Schutz für Inschriften

Live seit 24.12.2026 · Programm `5f96e3ee`

- Abfrage, ob auf einem Coin eine Inschrift liegt
- Eigener Index für geliehene Ketten als eigenes Programm (`lentd`).

Änderungen: [a504fd2](https://github.com/tbuuol/monOS/commit/a504fd2), [0a77dea](https://github.com/tbuuol/monOS/commit/0a77dea), [e40f0c2](https://github.com/tbuuol/monOS/commit/e40f0c2)

## 0.14.0 – Pepecoin-Testnet

Live seit 22.12.2026 · Programm `c46d5c9c`

- Eigener Knoten für das Pepecoin-Testnet.

Änderungen: [51e23e8](https://github.com/tbuuol/monOS/commit/51e23e8)

## 0.13.4 – Omni: genau ein NFT je Abfrage

Live seit 22.12.2026 · Programm `abffb66c`

Änderungen: [f95df9a](https://github.com/tbuuol/monOS/commit/f95df9a)

## 0.13.3 – MWEB auf Litecoin

Live seit 22.12.2026 · Programm `95f9ec89`

- MWEB-Index auch im Hauptnetz
- Kotia-Faucet als eigenes Programm (`kotfaucet`).

Änderungen: [19f41e8](https://github.com/tbuuol/monOS/commit/19f41e8), [1b9675b](https://github.com/tbuuol/monOS/commit/1b9675b)

## 0.13.2 – MWEB: Auszahlungen gekennzeichnet

Live seit 22.12.2026 · Programm `165d58c0`

Änderungen: [7ad5f1e](https://github.com/tbuuol/monOS/commit/7ad5f1e)

## 0.13.1 – MWEB: Transaktionen

Stand vom 21.12.2026

- Lesen, prüfen und weitergeben.

Änderungen: [633d064](https://github.com/tbuuol/monOS/commit/633d064)

## 0.13.0 – MWEB

Stand vom 21.12.2026

- MWEB-Index auf dem Litecoin-Testnet.

Änderungen: [9a3491b](https://github.com/tbuuol/monOS/commit/9a3491b)

## 0.12.5 – Scripte in lesbarer Form

Live seit 21.12.2026 · Programm `5dea6ce3`

Änderungen: [b4ac402](https://github.com/tbuuol/monOS/commit/b4ac402)

## 0.12.4 – Abfragen gettxout und getdifficulty

Live seit 21.12.2026 · Programm `9b7fc4af`

Änderungen: [e6eefb4](https://github.com/tbuuol/monOS/commit/e6eefb4)

## 0.12.3 – Sicherheit: Grenzen für Abfragen

Live seit 21.12.2026 · Programm `4805a76c`

Änderungen: [fb81ec2](https://github.com/tbuuol/monOS/commit/fb81ec2)

## 0.12.2 – Sicherheit: eigener Signierer

Live seit 21.12.2026 · Programm `9d757fc5`

- Die Staking-Schlüssel liegen in einem eigenen Programm (`kotsign`), nicht mehr im Knoten.

Änderungen: [bf579f8](https://github.com/tbuuol/monOS/commit/bf579f8)

## 0.12.1 – Sicherheit: Grenzen für Verbindungen

Live seit 20.12.2026 · Programm `ccfb3f40`

Änderungen: [b728f90](https://github.com/tbuuol/monOS/commit/b728f90)

## 0.12.0 – Sicherheit: Kotia-Kopfdaten

Live seit 20.12.2026 · Programm `a364ed15`

- Strengere Prüfung und feste Kontrollpunkte.

Änderungen: [5626509](https://github.com/tbuuol/monOS/commit/5626509)

## 0.11.4 – Litecoin-Testnet: richtige Adressen

Stand vom 20.12.2026

- Protokolle zeigen tltc1-Adressen.

Änderungen: [b81316a](https://github.com/tbuuol/monOS/commit/b81316a)

## 0.11.3 – BRC2.0 meldet seinen Stand

Live seit 20.12.2026 · Programm `9b52d029`

Änderungen: [438ed4e](https://github.com/tbuuol/monOS/commit/438ed4e)

## 0.11.2 – Kotia: Staking nimmt Transaktionen mit

Stand vom 19.12.2026

- Die Gebühren gehen an den Staker
- Eine Transaktion darf nicht älter sein als ihr Coin.

Änderungen: [39e4e63](https://github.com/tbuuol/monOS/commit/39e4e63), [99029ff](https://github.com/tbuuol/monOS/commit/99029ff)

## 0.11.1 – MoonBrix: Abfragen und Apps

Stand vom 19.12.2026

- Abfragen für das Wallet
- Auf Kotia bis 15.000 Bytes je OP_RETURN
- Apps und Eigenschaften gehören zur IP.

Änderungen: [2cbcce8](https://github.com/tbuuol/monOS/commit/2cbcce8), [c318b51](https://github.com/tbuuol/monOS/commit/c318b51), [51b8789](https://github.com/tbuuol/monOS/commit/51b8789), [23a78b0](https://github.com/tbuuol/monOS/commit/23a78b0)

## 0.11.0 – MoonBrix

Stand vom 18.12.2026

- TLDs, IPs, Dateien, Nachrichten und Token auf der Kette
- Für Kotia, Litecoin und Bitcoin.

Änderungen: [5818fa6](https://github.com/tbuuol/monOS/commit/5818fa6), [db97c8c](https://github.com/tbuuol/monOS/commit/db97c8c), [ce059a1](https://github.com/tbuuol/monOS/commit/ce059a1), [bfd2224](https://github.com/tbuuol/monOS/commit/bfd2224)

## 0.10.3 – Nach einer Umordnung geht nichts verloren

Stand vom 17.12.2026

- Transaktionen aus zurückgenommenen Blöcken kommen wieder in die Warteliste
- Omni nimmt alle ersetzten Blöcke zurück
- DEX auf dem Bitcoin-Testnet ab Block 0.

Änderungen: [04fdcef](https://github.com/tbuuol/monOS/commit/04fdcef), [5c344bd](https://github.com/tbuuol/monOS/commit/5c344bd), [9e66c9e](https://github.com/tbuuol/monOS/commit/9e66c9e), [a298068](https://github.com/tbuuol/monOS/commit/a298068)

## 0.10.2 – Fester Platz für einen Nachbarn

Live seit 16.12.2026 · Programm `b490aed0`

- Neue Einstellung `keep_peer`.

Änderungen: [82dde4c](https://github.com/tbuuol/monOS/commit/82dde4c)

## 0.10.1 – Mindestgebühr

Live seit 16.12.2026 · Programm `62b0e9e6`

- Unterschriften zählen mit wie in Core.

Änderungen: [df673c3](https://github.com/tbuuol/monOS/commit/df673c3)

## 0.10.0 – Omni-Regeln für die Testnetze

Stand vom 16.12.2026

- Class B und DEX-Zahlungen ohne Exodus-Adresse auf tLTC und tBTC.

Änderungen: [e52a477](https://github.com/tbuuol/monOS/commit/e52a477)

## 0.9.6 – Protokolle ohne Bewegungsliste

Live seit 15.12.2026 · Programm `6e71e2f0`

- Spart auf Litecoin rund 145 GB.

Änderungen: [dcbb614](https://github.com/tbuuol/monOS/commit/dcbb614), [3b76057](https://github.com/tbuuol/monOS/commit/3b76057), [e1b2e8c](https://github.com/tbuuol/monOS/commit/e1b2e8c), [5857f4a](https://github.com/tbuuol/monOS/commit/5857f4a)

## 0.9.5 – Ordinals in Teilen

Stand vom 13.12.2026

- Teile einzeln schaltbar
- Transaktionsindex im Format von Core
- Fehler beim Zurücknehmen von Blöcken behoben.

Änderungen: [55d0149](https://github.com/tbuuol/monOS/commit/55d0149)

## 0.9.4 – Ordinals: schnellere Liste

Stand vom 13.12.2026

Änderungen: [8cd908d](https://github.com/tbuuol/monOS/commit/8cd908d)

## 0.9.3 – Ketten sauber anhalten

Live seit 12.12.2026 · Programm `c758907c`

- Eine angehaltene Kette gibt ihre Datenbanken frei.

Änderungen: [114a71f](https://github.com/tbuuol/monOS/commit/114a71f)

## 0.9.2 – Große Transaktionen

Live seit 11.12.2026 · Programm `12c447b7`

- Die Größe zählt als Gewicht wie in Core. Inschriften wurden vorher abgelehnt.

Änderungen: [2681b5c](https://github.com/tbuuol/monOS/commit/2681b5c)

## 0.9.1 – BRC-20: Nacharbeit

Stand vom 11.12.2026

- Schnelleres Aufholen
- Die Kennzeichen von Bitcoin nennen die eigenen Regeln.

Änderungen: [9e592b3](https://github.com/tbuuol/monOS/commit/9e592b3), [27bd3ff](https://github.com/tbuuol/monOS/commit/27bd3ff), [38c8342](https://github.com/tbuuol/monOS/commit/38c8342), [a0bd172](https://github.com/tbuuol/monOS/commit/a0bd172), [217e5c6](https://github.com/tbuuol/monOS/commit/217e5c6), [6a71bc8](https://github.com/tbuuol/monOS/commit/6a71bc8)

## 0.9.0 – BRC-20

Live seit 11.12.2026 · Programm `08bc3e15`

- BRC-20 mit BRC2.0, SNS und .bitmap auf dem Bitcoin-Testnet.

Änderungen: [39ecff6](https://github.com/tbuuol/monOS/commit/39ecff6)

## 0.8.2 – Ordinals bis zum neuesten Block

Live seit 11.12.2026

- Transaktionsindex für Kotia
- Omni und Ordinals auf dem Bitcoin-Testnet
- Neue Blöcke kommen über die festen Verbindungen
- Jeder Index meldet seinen Stand.

Änderungen: [7600dce](https://github.com/tbuuol/monOS/commit/7600dce), [43c5973](https://github.com/tbuuol/monOS/commit/43c5973), [c21c6ae](https://github.com/tbuuol/monOS/commit/c21c6ae), [e7673b5](https://github.com/tbuuol/monOS/commit/e7673b5)

## 0.8.1 – Omni und Ordinals getrennt

Live seit 11.12.2026 · Programm `d0e6b1f4`

- Beide haben einen eigenen Index und bremsen die Coins nicht mehr.

Änderungen: [53e5313](https://github.com/tbuuol/monOS/commit/53e5313), [752fa7a](https://github.com/tbuuol/monOS/commit/752fa7a), [af9e5c2](https://github.com/tbuuol/monOS/commit/af9e5c2), [e066b7d](https://github.com/tbuuol/monOS/commit/e066b7d)

## 0.8.0 – Neue Datenbank

Stand vom 10.12.2026

- Index auf RocksDB statt LMDB
- Eigener Transaktionsindex.

Änderungen: [dd190aa](https://github.com/tbuuol/monOS/commit/dd190aa)

## 0.7.2 – Schneller aufholen

Live seit 10.12.2026 · Programm `7f32346b`

- Schreibpuffer im Arbeitsspeicher
- Transaktionen, die unserem Index voraus sind, warten auf den nächsten Block.

Änderungen: [a0e34b5](https://github.com/tbuuol/monOS/commit/a0e34b5), [9e2d65c](https://github.com/tbuuol/monOS/commit/9e2d65c)

## 0.7.1 – Dauerhafte Verbindungen

Live seit 09.12.2026 · Programm `0929ba96`

- Feste Verbindungen wie in Core, gesendete Transaktionen kommen wieder im Netz an.

Änderungen: [441ffe8](https://github.com/tbuuol/monOS/commit/441ffe8)

## 0.7.0 – Atomic Swaps

Stand vom 08.12.2026

- Swaps zwischen tARC, tLTC und tBTC: Der Knoten meldet, wer einen gesperrten Coin ausgegeben hat.

Änderungen: [eb37fe5](https://github.com/tbuuol/monOS/commit/eb37fe5)

## 0.6.0 – Bitcoin

Stand vom 07.12.2026

- Bitcoin-Hauptnetz als neue Kette.

Änderungen: [ca190f8](https://github.com/tbuuol/monOS/commit/ca190f8)

## 0.5.2 – Verbindungen und Protokolle

Live seit 07.12.2026

- Wartezeit vor neuen Versuchen wie in Core
- Ausgehende Verbindungen geben auch Blöcke weiter
- Die Kennung nennt die Core-Version der Kette
- LTC-20, .ltc und .litemap neu geschrieben.

Änderungen: [ebf7b4f](https://github.com/tbuuol/monOS/commit/ebf7b4f), [592d81b](https://github.com/tbuuol/monOS/commit/592d81b), [ac1c01a](https://github.com/tbuuol/monOS/commit/ac1c01a)

## 0.5.1 – Ordinals: schlankerer Index

Live seit 07.12.2026

- Der Index merkt sich nur noch, wo etwas steht.

Änderungen: [86d5406](https://github.com/tbuuol/monOS/commit/86d5406)

## 0.5.0 – Ordinals und Runes

Stand vom 06.12.2026

- Inschriften, Runes, LTC-20, .ltc-Namen und .litemap
- Index für einzelne Sats und für Adressen
- Ordinals und Omni zusammen auf Litecoin.

Änderungen: [1a4e4ea](https://github.com/tbuuol/monOS/commit/1a4e4ea), [9a18942](https://github.com/tbuuol/monOS/commit/9a18942), [1aae223](https://github.com/tbuuol/monOS/commit/1aae223), [3a4e509](https://github.com/tbuuol/monOS/commit/3a4e509), [ade94b7](https://github.com/tbuuol/monOS/commit/ade94b7), [b43c2de](https://github.com/tbuuol/monOS/commit/b43c2de), [a2aac25](https://github.com/tbuuol/monOS/commit/a2aac25), [b80f597](https://github.com/tbuuol/monOS/commit/b80f597)

## 0.4.4 – Omni: Abfragen

Live seit 06.12.2026 · Programm `4de98d5d`

- Die Abfragen von OmniLite unter denselben Namen.

Änderungen: [20f41dd](https://github.com/tbuuol/monOS/commit/20f41dd)

## 0.4.3 – Omni: Eigenschaften 1 und 2

Live seit 06.12.2026 · Programm `e04e4058`

- Fest eingebaut wie in OmniLite.

Änderungen: [7170b48](https://github.com/tbuuol/monOS/commit/7170b48)

## 0.4.2 – Keine Kopfdaten von sich selbst

Live seit 04.12.2026 · Programm `b2b50c5c`

- Der Knoten erkennt sich selbst und verlässt Nachbarn, die hinterherhängen.

Änderungen: [22f9b67](https://github.com/tbuuol/monOS/commit/22f9b67)

## 0.4.1 – Blöcke ohne MWEB-Teil

Stand vom 03.12.2026

- Knoten, die nicht nach MWEB fragen, bekommen die Blöcke so wie von Litecoin Core.

Änderungen: [d116409](https://github.com/tbuuol/monOS/commit/d116409)

## 0.4.0 – Omni

Stand vom 02.12.2026

- Omni nach den Regeln von OmniLite 0.18.1, zuerst auf dem Litecoin-Testnet
- Kotia: Scrypt-Mining ab 2027 wieder erlaubt (Regel von Kotia 1.1.0)
- Zwei Hänger nach einer Umordnung der Kette behoben.

Änderungen: [f2e22e4](https://github.com/tbuuol/monOS/commit/f2e22e4), [8668a19](https://github.com/tbuuol/monOS/commit/8668a19), [f2e8da3](https://github.com/tbuuol/monOS/commit/f2e8da3), [7e9965b](https://github.com/tbuuol/monOS/commit/7e9965b), [7d6cc59](https://github.com/tbuuol/monOS/commit/7d6cc59), [1884eb0](https://github.com/tbuuol/monOS/commit/1884eb0), [7d73991](https://github.com/tbuuol/monOS/commit/7d73991), [178f19d](https://github.com/tbuuol/monOS/commit/178f19d), [1884d1c](https://github.com/tbuuol/monOS/commit/1884d1c), [6a168e4](https://github.com/tbuuol/monOS/commit/6a168e4), [2e85f86](https://github.com/tbuuol/monOS/commit/2e85f86), [0ae946f](https://github.com/tbuuol/monOS/commit/0ae946f)

## 0.3.1 – Kleinerer Index

Stand vom 01.12.2026

- Index dicht neu schreiben (`chaind compact`)
- Kotia-Adressen auf demselben Ableitungspfad wie Electrum-Kotia.

Änderungen: [e76de77](https://github.com/tbuuol/monOS/commit/e76de77), [aa29fed](https://github.com/tbuuol/monOS/commit/aa29fed), [a6aaee2](https://github.com/tbuuol/monOS/commit/a6aaee2), [010f72c](https://github.com/tbuuol/monOS/commit/010f72c), [47cfb45](https://github.com/tbuuol/monOS/commit/47cfb45), [7c39014](https://github.com/tbuuol/monOS/commit/7c39014)

## 0.3.0 – Bitcoin-Testnet

Stand vom 01.12.2026

- Bitcoin-Testnet (testnet4) als neue Kette
- Genaue Prüfung der Schwierigkeit
- Eigene Transaktionen annehmen und senden.

Änderungen: [56953ce](https://github.com/tbuuol/monOS/commit/56953ce)

## 0.2.0 – Neuaufbau: ein Kern, ein Modul je Kette

Stand vom 30.11.2026

- Litecoin und Litecoin-Testnet
- Kotia mit Wallet und Staking
- Andere Knoten können sich mit uns verbinden.

Änderungen: [84a77d2](https://github.com/tbuuol/monOS/commit/84a77d2), [96aebd9](https://github.com/tbuuol/monOS/commit/96aebd9), [aff7216](https://github.com/tbuuol/monOS/commit/aff7216), [fe8789e](https://github.com/tbuuol/monOS/commit/fe8789e), [0cbc549](https://github.com/tbuuol/monOS/commit/0cbc549), [61cdd25](https://github.com/tbuuol/monOS/commit/61cdd25), [86c9460](https://github.com/tbuuol/monOS/commit/86c9460), [912d9bc](https://github.com/tbuuol/monOS/commit/912d9bc), [b5a9057](https://github.com/tbuuol/monOS/commit/b5a9057), [11b1d87](https://github.com/tbuuol/monOS/commit/11b1d87), [f9b27cc](https://github.com/tbuuol/monOS/commit/f9b27cc), [6d7151b](https://github.com/tbuuol/monOS/commit/6d7151b), [e9fac94](https://github.com/tbuuol/monOS/commit/e9fac94), [aaec023](https://github.com/tbuuol/monOS/commit/aaec023), [06d467d](https://github.com/tbuuol/monOS/commit/06d467d), [76a66f2](https://github.com/tbuuol/monOS/commit/76a66f2), [c3ef2d7](https://github.com/tbuuol/monOS/commit/c3ef2d7), [4fd7116](https://github.com/tbuuol/monOS/commit/4fd7116), [09d29cf](https://github.com/tbuuol/monOS/commit/09d29cf), [df328b0](https://github.com/tbuuol/monOS/commit/df328b0), [b72bfea](https://github.com/tbuuol/monOS/commit/b72bfea), [d0848a3](https://github.com/tbuuol/monOS/commit/d0848a3), [fc477e5](https://github.com/tbuuol/monOS/commit/fc477e5), [a87468c](https://github.com/tbuuol/monOS/commit/a87468c), [49aa56f](https://github.com/tbuuol/monOS/commit/49aa56f), [d0d6320](https://github.com/tbuuol/monOS/commit/d0d6320), [9b83326](https://github.com/tbuuol/monOS/commit/9b83326), [abb4669](https://github.com/tbuuol/monOS/commit/abb4669), [0c15667](https://github.com/tbuuol/monOS/commit/0c15667), [230096e](https://github.com/tbuuol/monOS/commit/230096e), [90e09f1](https://github.com/tbuuol/monOS/commit/90e09f1), [ff1b9ef](https://github.com/tbuuol/monOS/commit/ff1b9ef), [9009a99](https://github.com/tbuuol/monOS/commit/9009a99), [e7784bc](https://github.com/tbuuol/monOS/commit/e7784bc)

## 0.1.0 – Erste Fassung

Stand vom 14.11.2026

- Eigener Knoten, der jeden Block selbst prüft. Erster Test mit dem Pepecoin-Testnet.

Änderungen: [26da1c0](https://github.com/tbuuol/monOS/commit/26da1c0)
