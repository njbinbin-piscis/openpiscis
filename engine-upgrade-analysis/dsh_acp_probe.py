"""h3 acceptance probe: drive `dsh --profile acp` over newline-delimited
JSON-RPC stdio and complete a real prompt through the dimrouter
OpenAI-compatible gateway (no DEEPSEEK_API_KEY).

Flow: initialize -> session/new -> session/prompt("PONG") -> collect
session/update + final response. Prints every frame and stderr, then kills
the child.
"""
import json
import os
import queue
import re
import subprocess
import sys
import tempfile
import threading
import time

DSH_BIN = (
    r"D:\projects\openpiscis\engine-upgrade-analysis\dsh-runtime"
    r"\node_modules\@deepseek-ai\dsh\lib\bin.js"
)
CONFIG = r"C:\Users\bb_bi\AppData\Roaming\com.dimnuo.openpiscis\config.json"
OVERALL_TIMEOUT = 150


def _dpapi_unprotect(blob: bytes) -> bytes:
    import ctypes
    from ctypes import wintypes

    class DataBlob(ctypes.Structure):
        _fields_ = [("cbData", wintypes.DWORD), ("pbData", ctypes.POINTER(ctypes.c_byte))]

    buf = ctypes.create_string_buffer(blob, len(blob))
    data_in = DataBlob(
        len(blob), ctypes.cast(buf, ctypes.POINTER(ctypes.c_byte))
    )
    data_out = DataBlob()
    crypt32 = ctypes.windll.crypt32
    crypt32.CryptUnprotectData.argtypes = [
        ctypes.POINTER(DataBlob),
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.c_void_p,
        ctypes.c_void_p,
        wintypes.DWORD,
        ctypes.POINTER(DataBlob),
    ]
    crypt32.CryptUnprotectData.restype = wintypes.BOOL
    if not crypt32.CryptUnprotectData(
        ctypes.byref(data_in), None, None, None, None, 0x1, ctypes.byref(data_out)
    ):
        raise SystemExit(f"CryptUnprotectData failed: {ctypes.GetLastError()}")
    try:
        return ctypes.string_at(data_out.pbData, data_out.cbData)
    finally:
        ctypes.windll.kernel32.LocalFree(data_out.pbData)


def gateway_key() -> str:
    """The app stores keys as SecretStore.encrypt_hex (ChaCha20-Poly1305);
    the master key lives in .secret_key wrapped by Windows DPAPI."""
    from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305

    home = r"C:\Users\bb_bi\AppData\Roaming\com.dimnuo.openpiscis"
    key_file = os.path.join(home, ".secret_key")
    raw = open(key_file, "rb").read()
    magic = b"AGENTZ-KEY-V1:DPAPI\x00"
    if raw.startswith(magic):
        master = _dpapi_unprotect(raw[len(magic) :])
    else:
        master = raw
    cfg = json.load(open(CONFIG, encoding="utf-8"))
    stored = cfg.get("openai_api_key") or cfg.get("qwen_api_key") or ""
    if not stored:
        raise SystemExit("no key field in config")
    blob = bytes.fromhex(stored)
    plaintext = ChaCha20Poly1305(master).decrypt(blob[:12], blob[12:], None)
    key = plaintext.decode()
    if len(key) < 20:
        raise SystemExit("decrypted key looks invalid")
    return key


def pump(stream, tag, sink):
    for line in stream:
        sink.put((tag, line.rstrip("\n")))


def main() -> int:
    key = gateway_key()
    cwd = tempfile.mkdtemp(prefix="dsh-acp-probe-")
    env = dict(os.environ)
    env["OPENPISCIS_LLM_GATEWAY_KEY"] = key

    print(f"[probe] spawning dsh --profile acp (cwd={cwd})", flush=True)
    proc = subprocess.Popen(
        ["node", DSH_BIN, "--profile", "acp"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        cwd=cwd,
        env=env,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    out_q: queue.Queue = queue.Queue()
    threading.Thread(target=pump, args=(proc.stdout, "OUT", out_q), daemon=True).start()
    threading.Thread(target=pump, args=(proc.stderr, "ERR", out_q), daemon=True).start()

    def send(obj):
        line = json.dumps(obj, ensure_ascii=False)
        print(f"[send] {line[:300]}", flush=True)
        proc.stdin.write(line + "\n")
        proc.stdin.flush()

    def wait_id(msg_id, timeout):
        deadline = time.time() + timeout
        while time.time() < deadline:
            try:
                tag, line = out_q.get(timeout=1)
            except queue.Empty:
                if proc.poll() is not None:
                    return None, f"process exited code={proc.returncode}"
                continue
            print(f"[{tag}] {line[:400]}", flush=True)
            if tag == "OUT" and line.strip():
                try:
                    obj = json.loads(line)
                except ValueError:
                    continue
                if obj.get("id") == msg_id:
                    return obj, None
        return None, "timeout"

    send(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {"fs": {"readTextFile": True, "writeTextFile": True}},
            },
        }
    )
    init, err = wait_id(1, 30)
    if err:
        print(f"[probe] initialize failed: {err}", flush=True)
        proc.kill()
        return 2
    print(f"[probe] initialize ok: {json.dumps(init.get('result', {}))[:300]}", flush=True)

    send(
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {"cwd": cwd, "mcpServers": []},
        }
    )
    sess, err = wait_id(2, 30)
    if err or "result" not in (sess or {}):
        print(f"[probe] session/new failed: {err or sess}", flush=True)
        proc.kill()
        return 3
    session_id = sess["result"].get("sessionId")
    print(f"[probe] session: {session_id}", flush=True)

    send(
        {
            "jsonrpc": "2.0",
            "id": 3,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [
                    {"type": "text", "text": "Reply with exactly one word: PONG"}
                ],
            },
        }
    )
    final, err = wait_id(3, 100)
    if err:
        print(f"[probe] prompt failed: {err}", flush=True)
        proc.kill()
        return 4
    print(f"[probe] PROMPT RESULT: {json.dumps(final, ensure_ascii=False)[:600]}", flush=True)

    proc.stdin.close()
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as e:  # noqa: BLE001 - probe harness: report everything
        print(f"[probe] FATAL: {e}", flush=True)
        sys.exit(1)
