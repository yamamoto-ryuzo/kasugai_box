"""kasugai_box MCP サーバーの実プロセス疎通テスト。

使い方:
    cd server && cargo build
    python scripts/test_mcp.py
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXE = ROOT / "server" / "target" / "debug" / "kasugai_box.exe"
PORT = int(os.environ.get("KASUGAI_BOX_TEST_PORT", "18410"))
BASE = f"http://127.0.0.1:{PORT}"


def request(path: str, payload: dict | None = None, timeout: float = 10.0):
    data = None if payload is None else json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        BASE + path,
        data=data,
        headers={"Content-Type": "application/json"},
        method="POST" if payload is not None else "GET",
    )
    with urllib.request.urlopen(req, timeout=timeout) as res:  # nosec B310 - loopback test URL only
        return res.status, res.read().decode("utf-8")


def wait_health(timeout: float = 15.0) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            status, _ = request("/health", timeout=1.0)
            if status == 200:
                return
        except (OSError, urllib.error.URLError):
            pass
        time.sleep(0.25)
    raise RuntimeError("health check timed out")


def rpc(method: str, params: dict | None = None, rpc_id: int = 1):
    payload = {"jsonrpc": "2.0", "id": rpc_id, "method": method}
    if params is not None:
        payload["params"] = params
    status, body = request("/mcp", payload)
    assert status == 200, (method, status, body)
    data = json.loads(body)
    assert "error" not in data, data
    return data["result"]


def main() -> int:
    if not EXE.exists():
        print(f"debug exe がありません: {EXE}。先に cd server && cargo build を実行してください", file=sys.stderr)
        return 2
    env = os.environ.copy()
    env["KASUGAI_BOX_PORT"] = str(PORT)
    proc = subprocess.Popen(  # nosec B603 - fixed local test executable
        [str(EXE)], cwd=str(ROOT / "server"), env=env,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    try:
        wait_health()
        init = rpc("initialize", rpc_id=1)
        assert init["serverInfo"]["name"] == "kasugai_box", init
        tools = rpc("tools/list", rpc_id=2)["tools"]
        names = {tool["name"] for tool in tools}
        assert {"box_server_info", "box_server_status", "box_server_restart", "box_server_stop", "box_rest_request", "box_photos_process", "box_job_status", "box_job_cancel"} <= names, names
        # 公開名は全て box_<操作> 規約
        assert all(n.startswith("box_") for n in names), sorted(names)

        info = rpc("tools/call", {"name": "box_server_info", "arguments": {}}, rpc_id=3)
        assert not info.get("isError"), info
        assert "kasugai_box" in info["content"][0]["text"], info

        # 旧名（接頭辞なし）での呼び出しも受理される（段階的移行）
        legacy = rpc("tools/call", {"name": "server_info", "arguments": {}}, rpc_id=6)
        assert not legacy.get("isError"), legacy

        status_tool = rpc("tools/call", {"name": "box_server_status", "arguments": {}}, rpc_id=5)
        assert not status_tool.get("isError"), status_tool
        status_body = json.loads(status_tool["content"][0]["text"])
        assert status_body["status"] == 200, status_body

        health = rpc(
            "tools/call",
            {"name": "box_rest_request", "arguments": {"method": "GET", "path": "/health"}},
            rpc_id=4,
        )
        assert not health.get("isError"), health
        assert json.loads(health["content"][0]["text"])["status"] == 200, health

        print(f"OK: MCP 実サーバー疎通テスト成功 ({BASE}/mcp, tools={len(tools)})")
        return 0
    finally:
        try:
            request("/api/v1/server/stop", {}, timeout=2.0)
        except Exception:
            pass
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


if __name__ == "__main__":
    raise SystemExit(main())
