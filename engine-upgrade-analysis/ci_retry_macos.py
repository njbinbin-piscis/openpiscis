"""Deferred macOS-bundle retry: wait for GitHub's macOS runner congestion to
clear, re-run the failed jobs of the v0.9.2 run, then watch to completion.

Usage: python ci_retry_macos.py
"""
import sys
import time
import urllib.request

sys.path.insert(0, ".")
from ci_watch_v091 import REPO, TAG, api_get, get_pat  # noqa: E402

RUN_ID = "46456696732"
DELAY_SECONDS = 1800  # let the runner queue drain first
POLL_SECONDS = 60
MAX_POLLS = 60


def rerun_failed(pat: str) -> int:
    req = urllib.request.Request(
        f"https://api.github.com/repos/{REPO}/actions/runs/{RUN_ID}/rerun-failed-jobs",
        data=b"",
        headers={
            "Authorization": f"token {pat}",
            "User-Agent": "pw",
            "Accept": "application/vnd.github+json",
        },
    )
    with urllib.request.urlopen(req, timeout=30) as resp:
        return resp.status


def main() -> int:
    pat = get_pat()
    print(f"[retry] sleeping {DELAY_SECONDS // 60} min before retry", flush=True)
    time.sleep(DELAY_SECONDS)
    try:
        status = rerun_failed(pat)
        print(f"[retry] rerun-failed-jobs -> {status}", flush=True)
    except Exception as e:  # noqa: BLE001
        print(f"[retry] rerun failed: {e}", flush=True)
        return 1

    for i in range(MAX_POLLS):
        try:
            run = api_get(pat, f"/repos/{REPO}/actions/runs/{RUN_ID}")
        except Exception as e:  # noqa: BLE001
            print(f"[retry] poll {i}: api error {e}", flush=True)
            time.sleep(POLL_SECONDS)
            continue
        print(
            f"[retry] poll {i}: {run['status']}/{run.get('conclusion')}",
            flush=True,
        )
        if run["status"] == "completed":
            jobs = api_get(
                pat, f"/repos/{REPO}/actions/runs/{RUN_ID}/jobs?per_page=50"
            )["jobs"]
            for j in jobs:
                print(
                    f"  {j['name']} -> {j['conclusion']}",
                    flush=True,
                )
            rel = api_get(pat, f"/repos/{REPO}/releases/tags/{TAG}")
            print("assets:", [a["name"] for a in rel["assets"]], flush=True)
            ok = run.get("conclusion") == "success"
            print(f"FINAL: {run.get('conclusion')}", flush=True)
            return 0 if ok else 1
        time.sleep(POLL_SECONDS)
    print("GAVE_UP: still not completed", flush=True)
    return 2


if __name__ == "__main__":
    sys.exit(main())
