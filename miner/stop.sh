#!/bin/sh
# Merge-Miner beenden: alle Prozesse der Miner-uid 1016 (Sicherheits-Fix 2026-12-21, B-07: nach uid statt nach
# Kommandozeile), dann die GPU wieder nur fuer root
U=1016
for p in /proc/[0-9]*; do
	u=$(awk '/^Uid:/{print $2; exit}' $p/status 2>/dev/null)
	[ "$u" = "$U" ] && kill ${p#/proc/} 2>/dev/null && echo "beendet ${p#/proc/}"
done
GPU=/dev/dri/renderD128; chgrp 0 $GPU 2>/dev/null; chmod 600 $GPU 2>/dev/null
rm -f /state/build/alpine/work/mergemine/data/cookie
