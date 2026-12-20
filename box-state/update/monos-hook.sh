#!/bin/sh
# Umbenennung ArcadeOS -> monOS im entpackten Rootfs (Nutzer 2026-12-19, Plan /state/log/monos-rename-plan-2026-12-19.md).
# Aufruf durch box-update.sh --hook, Argument: das Rootfs-Verzeichnis (nachdem die neuen Dateien darueber liegen).
set -eu
R=${1:?Rootfs-Verzeichnis}
cd "$R"
mv_() { [ -e "$1" ] || { echo "fehlt: $1" >&2; exit 1; }; mv "$1" "$2"; echo "  mv $1 -> $2" >&2; }

# 1. Pfade
for b in config install update; do mv_ usr/sbin/arcadeos-$b usr/sbin/monos-$b; done
rm -f usr/sbin/arcadeos-admin   # neu gebaut als usr/sbin/monos-admin (Dateien-Verzeichnis)
[ -x usr/sbin/monos-admin ] || { echo "monos-admin fehlt" >&2; exit 1; }
mv_ usr/lib/arcadeos usr/lib/monos
mv_ usr/share/arcadeos usr/share/monos
mv_ etc/arcadeos etc/monos
mv_ etc/arcadeos-release etc/monos-release
mv_ etc/profile.d/arcadeos.sh etc/profile.d/monos.sh
mv_ etc/sysctl.d/50-arcadeos-net.conf etc/sysctl.d/50-monos-net.conf
mv_ etc/sysctl.d/60-arcadeos-hardening.conf etc/sysctl.d/60-monos-hardening.conf
mv_ etc/monos/update-keys/release-box-arcadeos.pub etc/monos/update-keys/release-box-monos.pub
for k in etc/monos/update-keys/*arcadeos*; do [ -e "$k" ] && mv_ "$k" "$(echo "$k" | sed 's/arcadeos/monos/g')"; done


# 1b. Symlink-Ziele: Schritt 2 aendert nur Dateiinhalte, nicht wohin Links zeigen.
#     (2026-12-19: /etc/network/interfaces -> /run/arcadeos/interfaces blieb stehen, eth0 kam nie hoch.)
find . -xdev -type l | while read -r l; do
	t=$(readlink "$l")
	case "$t" in *arcadeos*|*ArcadeOS*)
		n=$(echo "$t" | sed 's/ArcadeOS/monOS/g; s/arcadeos/monos/g')
		ln -sfn "$n" "$l"; echo "  ln $l -> $n" >&2;;
	esac
done

# 2. Texte (nur Textdateien; libstdc++-gdb.py ist fremd)
# Nur echte Textdateien: busybox grep kennt -I nicht, deshalb hier selbst pruefen (Datei ohne NUL-Byte).
# (2026-12-19: sed hatte monos-admin, libzstd und libefiboot verkuerzt -> Segfault.)
grep -rl -i arcadeos etc usr bin sbin 2>/dev/null | grep -v 'libstdc++' | while read -r f; do
	[ -L "$f" ] && continue
	tr -d '\000' < "$f" | cmp -s - "$f" || { echo "  binaer, unveraendert: $f" >&2; continue; }
	echo "  text: $f" >&2
	sed -i 's/ArcadeOS/monOS/g; s/ARCADEOS/MONOS/g; s/Arcadeos/Monos/g; s/arcadeos/monos/g' "$f"
done

# 3. Uebergang: alter Slot-Name in der Kernel-Zeile, alte Konfig-Partition "arcadeos"

/state/build/enter.sh python3 /tmp/trans.py /work/root >&2

# 4. Pruefen: kein Name mehr in Pfaden, Texte sauber, Skripte lesbar
left=$(find . -xdev -iname '*arcadeos*' | head -5)
[ -z "$left" ] || { echo "Pfade mit altem Namen: $left" >&2; exit 1; }
for f in usr/lib/monos/common.sh usr/lib/monos/apply-config usr/sbin/monos-update usr/sbin/monos-config usr/sbin/monos-install etc/init.d/S*; do
	case "$(head -c 20 "$f")" in '#!/bin/sh'*) sh -n "$f" || { echo "Syntax: $f" >&2; exit 1; };; esac
done
badl=$(find . -xdev -type l | while read -r l; do case "$(readlink "$l")" in *arcadeos*) echo "$l";; esac; done | head -5)
[ -z "$badl" ] || { echo "Symlinks mit altem Ziel: $badl" >&2; exit 1; }
[ "$(readlink etc/network/interfaces)" = /run/monos/interfaces ] || { echo "etc/network/interfaces falsch: $(readlink etc/network/interfaces)" >&2; exit 1; }
/state/build/enter.sh python3 /tmp/hc.py /work/root/usr/lib/monos/update-healthcheck >&2
grep -q offline-ok usr/lib/monos/update-healthcheck || { echo "healthcheck nicht gepatcht" >&2; exit 1; }
sh -n usr/lib/monos/update-healthcheck || { echo "Syntax: update-healthcheck" >&2; exit 1; }
echo "  Rest-Treffer (Binaerdateien): $(grep -rl -i arcadeos etc usr bin sbin 2>/dev/null | grep -v 'libstdc++' | tr '\n' ' ')" >&2
