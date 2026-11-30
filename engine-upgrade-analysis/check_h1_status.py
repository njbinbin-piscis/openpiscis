"""Compare Memory Consolidation run state across legacy and migrated DBs."""
import sqlite3

for tag, db in [
    ("OLD(com.piscis.desktop)", r"C:\Users\bb_bi\AppData\Roaming\com.piscis.desktop\piscis.db"),
    ("NEW(com.dimnuo.openpiscis)", r"C:\Users\bb_bi\AppData\Roaming\com.dimnuo.openpiscis\piscis.db"),
]:
    try:
        con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        row = con.execute(
            "select run_count, last_run_at, last_run_status from scheduled_tasks "
            "where name like '%onsolidation%'"
        ).fetchone()
        print(f"{tag} -> run_count={row[0]} last_run_at={row[1]} status={row[2]}")
        con.close()
    except Exception as e:
        print(f"{tag} ERR {e}")
