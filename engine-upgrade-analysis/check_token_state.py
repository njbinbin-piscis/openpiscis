"""Read-only: consolidation task state + dimrouter JWT freshness in the NEW data dir."""
import base64
import datetime
import json
import os
import re
import sqlite3

BASE = r"C:\Users\bb_bi\AppData\Roaming\com.dimnuo.openpiscis"

con = sqlite3.connect(f"file:{BASE}\\piscis.db?mode=ro", uri=True)
row = con.execute(
    "select run_count, last_run_at, last_run_status, cron_expression "
    "from scheduled_tasks where name like '%onsolidation%'"
).fetchone()
print("task:", row)
con.close()

cfg_path = os.path.join(BASE, "config.json")
mtime = datetime.datetime.fromtimestamp(os.path.getmtime(cfg_path))
print("config mtime:", mtime)

raw = open(cfg_path, encoding="utf-8").read()
m = re.search(r'"openai_api_key"\s*:\s*"(eyJ[\w-]+\.[\w-]+\.[\w-]+)"', raw)
if m:
    parts = m.group(1).split(".")
    pad = parts[1] + "=" * (-len(parts[1]) % 4)
    payload = json.loads(base64.urlsafe_b64decode(pad))
    exp = payload.get("exp", 0)
    iat = payload.get("iat", 0)
    now = datetime.datetime.now().timestamp()
    state = "EXPIRED" if exp < now else f"VALID ({int((exp - now) / 60)} min left)"
    print(
        "token iat:",
        datetime.datetime.fromtimestamp(iat),
        "| exp:",
        datetime.datetime.fromtimestamp(exp),
        "|",
        state,
    )
else:
    print("no jwt in config")
