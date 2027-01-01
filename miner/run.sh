#!/bin/sh
# Miner starten: run.sh Q <Hauptziel> <Mitfahrer|->   (mine.py; gerufen vom Waechter switch.sh)
# Sicherheits-Fix 2026-12-21 (B-07): der Miner (mine.py + GPU-Programm) laeuft als uid 1016, nicht als root, und
# schreibt nur in data/ (gehoert 1016). Was dieses Skript als root tut, geschieht in data/ nur als 1016 (kein
# Symlink-Trick: root schreibt dort nie selbst). Die GPU gehoert ihm nur, solange er laeuft.
D=/state/build/alpine/work/mergemine
W=$D/data
U=1016
RUNAS=/usr/lib/monos/runas; [ -x $RUNAS ] || RUNAS=/usr/lib/arcadeos/runas
# Nur das Litecoin-Testnetz braucht den Zugang mit Cookie (Liste der Peers); Kotia und Litecoin fragen den Share-Port
C=/state/ssd/chaind/ltctest/.cookie; [ "$2" = ltctest ] || C=
GPU=/dev/dri/renderD128
# chaind vergibt bei jedem Start einen neuen Cookie; mine.py liest die Kopie bei jeder Anfrage neu.
# Erst daneben schreiben, dann umbenennen: mine.py sieht nie eine halbe Datei.
neu() {
	[ -n "$C" ] && [ -s $C ] || return 1
	$RUNAS $U $U /usr/bin/cmp -s - $W/cookie < $C && return 1
	$RUNAS $U $U /bin/sh -c "umask 077; cat > $W/cookie.neu && mv -f $W/cookie.neu $W/cookie" < $C
}
neu || true
chgrp $U $GPU && chmod 660 $GPU
/state/build/enter.sh /usr/bin/python3 -c '
import os, sys
os.setgroups([]); os.setgid(1016); os.setuid(1016); os.nice(10)
os.chdir("/work/mergemine"); os.environ["HOME"] = "/work/mergemine/data"; os.environ["TMPDIR"] = "/work/mergemine/data/tmp"
os.execv("/usr/bin/python3", ["python3", "-u", "mine.py"] + sys.argv[1:])
' "$1" "$2" "$3" >> $D/mine.log 2>&1 &
M=$!
while sleep 5; kill -0 $M 2>/dev/null; do
	neu && echo "$(date '+%d. %H:%M:%S') chaind-Zugang erneuert" >> $D/mine.log
done
chgrp 0 $GPU; chmod 600 $GPU
rm -f $W/cookie $W/cookie.neu
