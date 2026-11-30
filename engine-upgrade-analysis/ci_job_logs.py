"""Print job conclusions for a run + the log tail of the first failed/cancelled job.

Usage: python ci_job_logs.py [run_id]
"""
import sys
import urllib.request

sys.path.insert(0, ".")
from ci_watch_v091 import api_get, get_pat  # noqa: E402

REPO = "njbinbin-piscis/openpiscis"


def main() -> int:
    run_id = sys.argv[1] if len(sys.argv) > 1 else "46456696732"
    pat = get_pat()
    jobs = api_get(pat, f"/repos/{REPO}/actions/runs/{run_id}/jobs?per_page=50")["jobs"]
    for j in jobs:
        print(
            f"{j['name']} | {j['status']} | {j['conclusion']} | "
            f"{j['started_at']} -> {j['completed_at']}"
        )
        for s in j["steps"] or []:
            if s["conclusion"] in ("failure", "cancelled"):
                print(f"    BAD STEP: {s['name']} ({s['conclusion']})")

    bad = [j for j in jobs if j["conclusion"] in ("failure", "cancelled")]
    if not bad:
        print("no failed/cancelled jobs")
        return 0
    target = bad[0]
    print(f"\n=== log tail of {target['name']} (job {target['id']}) ===")
    req = urllib.request.Request(
        f"https://api.github.com/repos/{REPO}/actions/jobs/{target['id']}/logs",
        headers={"Authorization": f"token {pat}", "User-Agent": "pw"},
    )
    try:
        data = urllib.request.urlopen(req, timeout=30).read().decode("utf-8", "replace")
        print(data[-3000:])
    except Exception as e:  # noqa: BLE001
        print("logs fetch err:", e)
    return 1


if __name__ == "__main__":
    sys.exit(main())
