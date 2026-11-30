"""Read-only inspection of the live app DB: scheduled task run status.

Verifies the Memory Consolidation fix (plan item h1) without touching
production data — opens SQLite in mode=ro.
"""
import sqlite3

DB = r"C:\Users\bb_bi\AppData\Roaming\com.piscis.desktop\piscis.db"

con = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
con.row_factory = sqlite3.Row

tabs = [r[0] for r in con.execute(
    "select name from sqlite_master where type='table' order by name")]
print("TASK-LIKE TABLES:", [t for t in tabs
                            if any(k in t.lower() for k in ("task", "sched", "job"))])

for t in tabs:
    if any(k in t.lower() for k in ("task", "sched")):
        cols = [c[1] for c in con.execute(f"PRAGMA table_info({t})")]
        print(f"\n{t} cols: {cols}")
        for where in (
            "name like '%onsolidation%'",
            "title like '%onsolidation%'",
            "template like '%memory_consolidation%'",
            "prompt like '%memory_consolidation%'",
        ):
            try:
                rows = con.execute(f"select * from {t} where {where}").fetchall()
            except sqlite3.Error:
                continue
            for row in rows:
                print(f"  ROW ({where}):", dict(row))
            if rows:
                break

con.close()
