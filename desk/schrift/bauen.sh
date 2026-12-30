#!/bin/sh
# Die Zeichen fuer Russisch (Iosevka) und Chinesisch (Noto Sans CJK SC), beide OFL: nur was src/sprache.rs braucht.
# Aufruf: bauen.sh ORDNER-MIT-DEN-ORIGINALEN (Iosevka-Regular.ttc, NotoSansCJK-Regular.ttc); braucht python3 mit fonttools
cd "$(dirname "$0")" || exit 1
python3 -c '
print("".join(sorted({c for c in open("../src/sprache.rs", encoding="utf-8").read() if "\u2e80" <= c <= "\uffef"} | set("年月日"))), end="")' > zeichen.txt
pyftsubset "$1/Iosevka-Regular.ttc" --font-number=0 --unicodes=0400-045F,2013 --layout-features= --no-hinting --desubroutinize --output-file=Kyrillisch.ttf || exit 1
pyftsubset "$1/NotoSansCJK-Regular.ttc" --font-number=2 --text-file=zeichen.txt --layout-features= --no-hinting --desubroutinize --output-file=Chinesisch.otf || exit 1
rm zeichen.txt; ls -la
