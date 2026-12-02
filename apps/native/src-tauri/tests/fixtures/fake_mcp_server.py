#!/usr/bin/env python3
"""Fake MCP server for marvis's integration tests — newline-delimited
JSON-RPC 2.0 over stdin/stdout. Canned answers for initialize /
tools/list / tools/call; the `die` tool exits the process mid-call so
death-path tests have a real corpse."""
import json
import os
import sys

TOOLS = [
    {
        "name": "echo",
        "description": "Echo back the text argument.",
        "inputSchema": {
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"],
        },
    },
    {
        "name": "fail",
        "description": "Always returns an error result.",
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "die",
        "description": "Kill the server process mid-call.",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


def reply(id_, result):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": id_, "result": result}) + "\n")
    sys.stdout.flush()


def error(id_, code, message):
    sys.stdout.write(
        json.dumps({"jsonrpc": "2.0", "id": id_, "error": {"code": code, "message": message}}) + "\n"
    )
    sys.stdout.flush()


for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        msg = json.loads(line)
    except json.JSONDecodeError:
        continue
    method = msg.get("method")
    id_ = msg.get("id")
    if method == "initialize":
        reply(id_, {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "serverInfo": {"name": "fake-mcp", "version": "0.0.1"},
        })
    elif method == "notifications/initialized":
        pass  # a notification — never answered
    elif method == "tools/list":
        reply(id_, {"tools": TOOLS})
    elif method == "tools/call":
        params = msg.get("params") or {}
        name = params.get("name")
        args = params.get("arguments") or {}
        if name == "echo":
            reply(id_, {"content": [{"type": "text", "text": str(args.get("text", ""))}]})
        elif name == "fail":
            reply(id_, {"content": [{"type": "text", "text": "boom"}], "isError": True})
        elif name == "die":
            os._exit(1)  # die mid-call: no response, pipes close
        else:
            error(id_, -32602, "unknown tool")
    elif id_ is not None:
        error(id_, -32601, "method not found")
