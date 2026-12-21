#!/bin/sh
# monos-nft statisch bauen (Alpine-Build-Umgebung: apk add nftables-dev nftables-static libnftnl-dev libmnl-static gmp-static jansson-static)
set -eu
cd "$(dirname "$0")"
gcc -static -O2 -Wall -o monos-nft monos-nft.c -lnftables -lnftnl -lmnl -lgmp -ljansson
strip monos-nft
