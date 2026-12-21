/*
 * monos-nft - kleiner, statisch gebauter Ersatz fuer "nft" (libnftables), fuer die Firewall von monOS
 * (Sicherheits-Review 2026-12-20, C-06). Aufruf:
 *   monos-nft -f <datei>      Regeln aus einer Datei laden (atomar)
 *   monos-nft <befehl ...>    ein nft-Befehl, z.B. "list ruleset" oder "flush ruleset"
 */
#include <nftables/libnftables.h>
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv) {
	struct nft_ctx *ctx = nft_ctx_new(NFT_CTX_DEFAULT);
	int rc;
	if (!ctx) {
		fprintf(stderr, "monos-nft: kein nft-Kontext\n");
		return 1;
	}
	if (argc == 3 && strcmp(argv[1], "-f") == 0) {
		rc = nft_run_cmd_from_filename(ctx, argv[2]);
	} else if (argc >= 2) {
		char cmd[4096] = "";
		size_t n = 0;
		for (int i = 1; i < argc; i++) {
			size_t l = strlen(argv[i]);
			if (n + l + 2 >= sizeof cmd) {
				fprintf(stderr, "monos-nft: Befehl zu lang\n");
				return 2;
			}
			if (i > 1) cmd[n++] = ' ';
			memcpy(cmd + n, argv[i], l);
			n += l;
			cmd[n] = 0;
		}
		rc = nft_run_cmd_from_buffer(ctx, cmd);
	} else {
		fprintf(stderr, "Aufruf: monos-nft -f <datei> | monos-nft <nft-befehl>\n");
		return 2;
	}
	nft_ctx_free(ctx);
	return rc ? 1 : 0;
}
