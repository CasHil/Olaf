/* Print every record of an Olaf LMDB index, for python_check.sh.
 *
 *   lmdb_dump FOLDER
 *
 * Keys and values are printed in hex, database by database. In a metadata
 * row C leaves the struct padding (bytes 4-7) and the path bytes after its
 * NUL uninitialised, so those bytes are printed as "..": they differ between
 * two runs of the same C program. */
#include <stdio.h>
#include <string.h>
#include "lmdb.h"

static void dump(MDB_txn *txn, const char *name) {
	MDB_dbi dbi;
	if (mdb_dbi_open(txn, name, 0, &dbi)) {
		printf("[%s] missing\n", name);
		return;
	}
	MDB_stat st;
	mdb_stat(txn, dbi, &st);
	printf("[%s] %zu entries\n", name, st.ms_entries);
	MDB_cursor *cursor;
	mdb_cursor_open(txn, dbi, &cursor);
	MDB_val k, v;
	int metadata = !strcmp(name, "olaf_resource_map");
	while (!mdb_cursor_get(cursor, &k, &v, MDB_NEXT)) {
		const unsigned char *key = k.mv_data, *value = v.mv_data;
		for (size_t i = 0; i < k.mv_size; i++) printf("%02x", key[i]);
		printf(" ");
		int ended = 0;
		for (size_t i = 0; i < v.mv_size; i++) {
			int unset = metadata && v.mv_size == 528 && ((i >= 4 && i < 8) || (i >= 16 && ended));
			if (metadata && i >= 16 && !value[i]) ended = 1;
			if (unset) printf("..");
			else printf("%02x", value[i]);
		}
		printf("\n");
	}
	mdb_cursor_close(cursor);
}

int main(int argc, char **argv) {
	if (argc != 2) return 2;
	MDB_env *env;
	MDB_txn *txn;
	mdb_env_create(&env);
	mdb_env_set_maxdbs(env, 3);
	mdb_env_set_mapsize(env, (size_t)1 << 40);
	if (mdb_env_open(env, argv[1], MDB_RDONLY, 0664) || mdb_txn_begin(env, NULL, MDB_RDONLY, &txn)) {
		printf("cannot open %s\n", argv[1]);
		return 1;
	}
	dump(txn, "olaf_fingerprints");
	dump(txn, "olaf_resource_map");
	dump(txn, "olaf_profile");
	mdb_txn_abort(txn);
	mdb_env_close(env);
	return 0;
}
