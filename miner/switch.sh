#!/bin/sh
# Waechter des Miners (Admin, Reiter "Miner"). Laeuft als root, schaut alle 3 s:
#   /state/arcade/miner.on    vom Admin geschrieben, Inhalt = boot_id; gilt nur fuer diesen Systemstart (nach Reboot aus)
#   /state/arcade/miner.json  die Auswahl: Hauptziel, Mitfahrer (wahl.sh: nur Werte aus festen Listen)
#   startet run.sh bzw. stop.sh, bei einer neuen Auswahl erst das eine, dann das andere, und schreibt
#   /state/web/monitor/miner.json (Monitor-Seite und Admin lesen sie)
#   auszahlung -> /run/monos/miner-pay: die Adressen fuer die Anzeige im Admin
D=/state/build/alpine/work/mergemine
SW=/state/arcade/miner.on
CONF=/state/arcade/miner.json
OUT=/state/web/monitor/miner.json
PAY=/run/monos/miner-pay
B=$(cat /proc/sys/kernel/random/boot_id)
# Sicherheits-Fix 2026-12-21 (B-07): der Miner laeuft als 1016; seinen Stand (data/status.json) liest root nur als 1016
U=1016
RUNAS=/usr/lib/monos/runas; [ -x $RUNAS ] || RUNAS=/usr/lib/arcadeos/runas
cd $D || exit 1
. ./wahl.sh
LAST=
# laeuft er? mit welcher Auswahl, sagt seine Kommandozeile
laeuft() { pgrep -f "$1" >/dev/null; }
while :; do
	if [ ! -f $PAY ] || [ auszahlung -nt $PAY ]; then
		sed -nE 's/^(kot|ltctest|ltcmain|tpep|pep|doge) +([A-Za-z0-9]{20,90})( .*)?$/\1 \2/p' auszahlung > $PAY.tmp && chmod 644 $PAY.tmp && mv $PAY.tmp $PAY
	fi
	want=false; [ "$(cat $SW 2>/dev/null)" = "$B" ] && want=true
	gut=true; wahl $CONF || gut=false
	$gut || want=false
	run=false; laeuft 'run\.sh Q|mine\.py Q' && run=true
	if $want && ! $run; then
		LAST="$HAUPT $MIT"
		setsid ./run.sh Q $HAUPT $MIT >/dev/null 2>&1 </dev/null &
		logger -t mergemine "Schalter an: Miner gestartet ($LAST)"; run=true
	elif $run && laeuft 'mine\.py Q'; then
		[ -n "$LAST" ] || LAST=$(for p in $(pgrep -f 'mine\.py Q'); do tr '\0' ' ' < /proc/$p/cmdline; echo; done 2>/dev/null | sed -nE 's/^python3 -u mine\.py Q ([a-z]+) ([a-z,-]+) *$/\1 \2/p' | head -n 1)
		if ! $want; then
			./stop.sh >/dev/null; logger -t mergemine "Schalter aus: Miner beendet"
		elif [ "$LAST" != "$HAUPT $MIT" ]; then
			# run.sh raeumt noch auf (GPU, Cookie); gestartet wird erst, wenn auch es zu Ende ist
			./stop.sh >/dev/null; logger -t mergemine "neue Auswahl ($HAUPT $MIT): Miner haelt an"
		fi
	fi
	m=null; laeuft 'mine\.py Q' && m=$($RUNAS $U $U /usr/bin/head -c 8192 $D/data/status.json 2>/dev/null)
	case "$m" in \{*\}) ;; *) m=null;; esac
	printf '{"on":%s,"running":%s,"t":%s,"conf":%s,"miner":%s}\n' $want $run "$(date +%s)" $gut "$m" > $OUT.tmp && chmod 644 $OUT.tmp && mv $OUT.tmp $OUT
	sleep 3
done
