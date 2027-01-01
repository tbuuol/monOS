# Die Auswahl des Betreibers, vom Admin als eine Zeile geschrieben (admin/src/miner.rs):
#   {"main":"kot","merge":true,"coins":["tpep","pep","doge"]}
# wahl DATEI setzt HAUPT (kot, ltctest, ltcmain) und MIT (tpep,pep,doge in dieser Reihenfolge, - = keiner).
# Es gilt nur, was in diesen Listen steht; sonst ist die Rueckgabe 1 und es wird nicht gestartet.
# Ohne Datei: wie bis Ende 2026, Litecoin Testnet mit allen dreien.
wahl() {
	HAUPT=ltctest; MIT=tpep,pep,doge
	[ -e "$1" ] || [ -L "$1" ] || return 0
	HAUPT=; MIT=-
	[ -f "$1" ] && [ ! -L "$1" ] || return 1
	_s=$(head -c 300 "$1" | tr -d '\n')
	case "$_s" in '{"main":"'*'","merge":'*',"coins":['*']}') ;; *) return 1;; esac
	_h=${_s#'{"main":"'}; _h=${_h%%\"*}
	_r=${_s#"{\"main\":\"$_h\",\"merge\":"}; _m=${_r%%,*}; _c=${_r#"$_m,\"coins\":["}; _c=${_c%']}'}
	case "$_h" in kot|ltctest|ltcmain) ;; *) return 1;; esac
	case "$_m" in true|false) ;; *) return 1;; esac
	_t=; _p=; _d=
	while [ -n "$_c" ]; do
		case "${_c%%,*}" in '"tpep"') _t=tpep,;; '"pep"') _p=pep,;; '"doge"') _d=doge,;; *) return 1;; esac
		case "$_c" in *,*) _c=${_c#*,};; *) _c=;; esac
	done
	HAUPT=$_h
	# bei Kotia kann keiner mitfahren
	[ $_m = true ] && [ $_h != kot ] && MIT=$_t$_p$_d && MIT=${MIT%,}
	[ -n "$MIT" ] || MIT=-
	return 0
}
