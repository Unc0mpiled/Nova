#!/usr/bin/env python3
"""NOVA JSONL backend example. stdout is reserved for protocol messages."""
import json
import sys

state = {"volume": 50, "enabled": True}

def dispatch(req):
    op = req.get("op")
    if op == "shutdown":
        return None, True
    if op == "get":
        key = req["key"]
        if key not in state:
            raise ValueError(f"Unknown state key: {key}")
        return state[key], False
    if op == "set":
        key = req["key"]
        if key not in state:
            raise ValueError(f"Unknown state key: {key}")
        state[key] = req["value"]
        return True, False
    if op != "call":
        raise ValueError(f"Unknown operation: {op}")
    method, args = req["method"], req.get("args", [])
    if method == "add": return sum(args), False
    if method == "double": return args[0] * 2, False
    if method == "get_pair": return ["NOVA", 42], False
    if method == "describe": return {"count": len(args), "items": args}, False
    if method == "fail": raise ValueError("Example backend error")
    raise ValueError(f"Unknown method: {method}")

for line in sys.stdin:
    try:
        req = json.loads(line)
        if req.get("protocol") != 1:
            raise ValueError("Unsupported protocol version")
        result, shutdown = dispatch(req)
        if shutdown:
            break
        response = {"protocol": 1, "id": req["id"], "ok": True, "result": result}
    except Exception as exc:
        print(f"backend request failed: {exc}", file=sys.stderr, flush=True)
        response = {"protocol": 1, "id": req.get("id", 0) if "req" in locals() else 0,
                    "ok": False, "error": {"message": str(exc)}}
    print(json.dumps(response, separators=(",", ":")), flush=True)
