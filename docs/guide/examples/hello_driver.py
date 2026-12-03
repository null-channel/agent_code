#!/usr/bin/env python3
"""A minimal agentcode driver in Python, speaking the stdio driver protocol.

Every turn answers "Hello. You said: " followed by the prompt's text.
"""
import json
import sys

turns = 0


def send(msg):
    msg["jsonrpc"] = "2.0"
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


def event(session_id, ev):
    send({"method": "driver/event", "params": {"session_id": session_id, "event": ev}})


def reply(rid, result):
    send({"id": rid, "result": result})


for line in sys.stdin:
    msg = json.loads(line)
    method, rid, p = msg.get("method"), msg.get("id"), msg.get("params") or {}

    if method == "driver/initialize":
        reply(rid, {"protocol": min(p["protocol"], 1),
                    "driver": {"kind": "hello-py", "name": "Hello (Python)", "version": "0.1.0"}})
    elif method == "driver/probe":
        reply(rid, {"installed": True, "models": [], "config": []})
    elif method == "session/open":
        event(p["session_id"], {"type": "ready", "config": {}})
        reply(rid, {"capabilities": {}, "config": {}})
    elif method == "turn/start":
        sid = p["session_id"]
        turns += 1
        turn, item = f"t{turns}", f"t{turns}-reply"
        text = " ".join(b["text"] for b in p["input"] if b.get("type") == "text")
        event(sid, {"type": "turn_started", "turn_id": turn})
        event(sid, {"type": "item_started", "item": {
            "id": item, "status": "in_progress", "kind": "agent_message", "text": ""}})
        event(sid, {"type": "item_delta", "item_id": item, "channel": "text",
                    "text": "Hello. You said: " + text})
        event(sid, {"type": "item_completed", "item": {
            "id": item, "status": "completed", "kind": "agent_message",
            "text": "Hello. You said: " + text}})
        event(sid, {"type": "turn_completed", "turn_id": turn, "stop_reason": "end_turn"})
        reply(rid, {})
    elif method in ("turn/interrupt", "session/close", "request/resolve"):
        reply(rid, {})
    elif method == "driver/shutdown":
        reply(rid, {})
        break
    elif rid is not None:
        send({"id": rid, "error": {"code": -32005, "message": f"`{method}` is not supported",
                                   "data": {"capability": method}}})
