"""Switch the Memory Consolidation schedule to every-minute so a running
app fires it within ~60s (h1 verification), and back to the daily 04:00
cron afterwards (usage: set_consolidation_cron.py restore|arm).

Backs up the original cron next to the DB before the first change.
"""
import datetime
import json
import os
import sqlite3
import sys

DB = r"C:\Users\bb_bi\AppData\Roaming\com.dimnuo.openpiscis\piscis.db"
BACKUP = r"C:\Users\bb_bi\AppData\Roaming\com.dimnuo.openpiscis\cron_backup.json"
WHERE = "name like '%onsolidation%'"


def main() -> int:
    mode = sys.argv[1] if len(sys.argv) > 1 else "arm"
    con = sqlite3.connect(DB)
    con.row_factory = sqlite3.Row
    row = con.execute(f"select * from scheduled_tasks where {WHERE}").fetchone()
    if row is None:
        print("TASK_NOT_FOUND")
        return 1
    current = row["cron_expression"] if "cron_expression" in row.keys() else None
    print("columns:", [k for k in row.keys()])
    if mode == "arm":
        if not os.path.exists(BACKUP):
            json.dump(
                {"cron_expression": current, "at": datetime.datetime.now().isoformat()},
                open(BACKUP, "w"),
            )
        con.execute(
            f"update scheduled_tasks set cron_expression='* * * * *' where {WHERE}"
        )
        con.commit()
        print("armed: cron -> * * * * * (was", current, ")")
    else:
        con.execute(
            f"update scheduled_tasks set cron_expression='0 4 * * *' where {WHERE}"
        )
        con.commit()
        print("restored: cron -> 0 4 * * * (was", current, ")")
    row = con.execute(
        f"select cron_expression from scheduled_tasks where {WHERE}"
    ).fetchone()
    print("now cron =", row["cron_expression"])
    con.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
