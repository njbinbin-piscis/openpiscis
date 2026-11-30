"""Cross-test every candidate key against both endpoints to find the
credential pair the running app actually uses for qwen4-max."""
import json
import time
import urllib.request

P = r"C:\Users\bb_bi\AppData\Roaming\com.dimnuo.openpiscis\config.json"
cfg = json.load(open(P, encoding="utf-8"))
ali = cfg.get("custom_base_url", "")
lp0 = (cfg.get("llm_providers") or [{}])[0]
mimo = lp0.get("base_url", "")

tests = [
    ("mimo-key@mimo", mimo, lp0.get("api_key", "")),
    ("mimo-key@ali", ali, lp0.get("api_key", "")),
    ("qwen-key@mimo", mimo, cfg.get("qwen_api_key", "")),
    ("qwen-key@ali", ali, cfg.get("qwen_api_key", "")),
    ("openai-key@mimo", mimo, cfg.get("openai_api_key", "")),
]

for name, base, key in tests:
    if not base or not key:
        print(f"TEST {name}: skip (empty)")
        continue
    body = json.dumps(
        {
            "model": "qwen4-max",
            "messages": [{"role": "user", "content": "reply with the single word PONG"}],
            "max_tokens": 16,
        }
    ).encode()
    req = urllib.request.Request(
        base + "/chat/completions",
        data=body,
        headers={"Content-Type": "application/json", "Authorization": "Bearer " + key},
    )
    t0 = time.time()
    try:
        with urllib.request.urlopen(req, timeout=40) as r:
            d = json.loads(r.read())
            content = d["choices"][0]["message"]["content"][:60]
            print(f"TEST {name}: OK ({time.time() - t0:.1f}s) -> {content!r}")
    except Exception as e:  # noqa: BLE001
        print(f"TEST {name}: FAIL {str(e)[:160]}")
