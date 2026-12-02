# SPDX-License-Identifier: Apache-2.0
"""The plugin, and what a tool can ask its host while it runs."""

import asyncio
import json
import sys
from dataclasses import dataclass

from .wire import (
    INVALID_PARAMS,
    METHOD_NOT_FOUND,
    PARSE_ERROR,
    PROTOCOL_VERSION,
    RpcError,
    Wire,
)


@dataclass
class Result:
    """What a tool answers. A tool that failed at its job sets is_error."""

    text: str
    structured: dict | None = None
    is_error: bool = False


class Ctx:
    def __init__(self, wire: Wire, request_id, progress_token):
        self._wire = wire
        self.request_id = request_id
        self.progress_token = progress_token

    async def settings(self) -> dict:
        return (await self._wire.request("alexia/settings/get", {}))["settings"]

    async def status(self, key: str, value: str) -> None:
        await self._wire.request("alexia/settings/set", {"key": key, "value": value})

    async def kv_get(self, key: str):
        """None when unset."""
        return (await self._wire.request("alexia/storage/kv/get", {"key": key})).get("value")

    async def kv_set(self, key: str, value) -> None:
        await self._wire.request("alexia/storage/kv/set", {"key": key, "value": value})

    async def insert(self, table: str, row: dict) -> int:
        params = {"table": table, "row": row}
        return (await self._wire.request("alexia/storage/insert", params))["rowid"]

    async def select(self, table: str, where: dict | None = None, limit: int | None = None) -> list:
        params = {"table": table}
        if where is not None:
            params["where"] = where
        if limit is not None:
            params["limit"] = limit
        return (await self._wire.request("alexia/storage/select", params))["rows"]

    async def capability(self, cap: str, arguments: dict | None = None) -> dict:
        params = {"cap": cap}
        if arguments is not None:
            params["arguments"] = arguments
        return await self._wire.request("alexia/capability/call", params)

    async def answers(self, cap: str) -> tuple[bool, bool]:
        result = await self._wire.request("alexia/answers", {"cap": cap})
        return result["answers"], result["here"]

    async def progress(self, progress: float, total: float | None = None, message: str = "") -> None:
        """Does nothing when the caller did not ask for progress."""
        if self.progress_token is None:
            return
        params = {"progressToken": self.progress_token, "progress": progress}
        if total is not None:
            params["total"] = total
        if message:
            params["message"] = message
        self._wire.send({"method": "notifications/progress", "params": params})

    async def sample(self, messages: list, max_tokens: int = 512) -> str:
        """Asks the owner's model and returns the text of its answer."""
        params = {"messages": messages, "maxTokens": max_tokens}
        content = (await self._wire.request("sampling/createMessage", params))["content"]
        # MCP allows one block or a list of them.
        blocks = content if isinstance(content, list) else [content]
        return "".join(block.get("text", "") for block in blocks)


class Plugin:
    def __init__(self, name: str, version: str):
        self.name = name
        self.version = version
        self._tools = {}

    def tool(self, name: str, description: str, input_schema: dict, meta: dict | None = None):
        """Decorates `async def handler(ctx, arguments) -> Result`."""

        def register(handler):
            listed = {"name": name, "description": description, "inputSchema": input_schema}
            if meta is not None:
                listed["_meta"] = meta
            self._tools[name] = (listed, handler)
            return handler

        return register

    def run(self) -> None:
        """Serves until the host closes stdin."""
        wire = Wire()
        # stdout is the wire, so a stray print() goes to stderr, where the host logs it.
        stdout, sys.stdout = sys.stdout, sys.stderr
        try:
            asyncio.run(self._serve(wire))
        finally:
            sys.stdout = stdout

    async def _serve(self, wire: Wire) -> None:
        running = {}
        while line := await wire.readline():
            if not line.strip():
                continue
            try:
                message = json.loads(line)
                if not isinstance(message, dict):
                    raise ValueError("not an object")
            except ValueError as error:
                wire.send({"id": None, "error": {"code": PARSE_ERROR, "message": str(error)}})
                continue
            method = message.get("method")
            params = message.get("params") or {}
            if method is None:
                wire.resolve(message)
            elif "id" not in message:
                if method == "notifications/cancelled":
                    task = running.pop(json.dumps(params.get("requestId")), None)
                    if task is not None:
                        task.cancel()
            else:
                request_id = message["id"]
                key = json.dumps(request_id)
                task = asyncio.create_task(self._answer(wire, request_id, method, params))
                running[key] = task
                task.add_done_callback(lambda _, key=key: running.pop(key, None))
        # asyncio.run cancels whatever is still running: the host is gone.

    async def _answer(self, wire: Wire, request_id, method: str, params: dict) -> None:
        try:
            result = await self._handle(wire, request_id, method, params)
        except RpcError as error:
            wire.send({"id": request_id, "error": {"code": error.code, "message": error.message}})
        else:
            wire.send({"id": request_id, "result": result})

    async def _handle(self, wire: Wire, request_id, method: str, params: dict) -> dict:
        if method == "initialize":
            return {
                "protocolVersion": PROTOCOL_VERSION,
                "serverInfo": {"name": self.name, "version": self.version},
                "capabilities": {"tools": {"listChanged": True}},
            }
        if method == "ping":
            return {}
        if method == "tools/list":
            return {"tools": [listed for listed, _ in self._tools.values()]}
        if method != "tools/call":
            raise RpcError(METHOD_NOT_FOUND, "Method not found")
        name = params.get("name")
        if name not in self._tools:
            raise RpcError(INVALID_PARAMS, f"no tool `{name}`")
        ctx = Ctx(wire, request_id, (params.get("_meta") or {}).get("progressToken"))
        try:
            result = await self._tools[name][1](ctx, params.get("arguments") or {})
            body = {
                "content": [{"type": "text", "text": result.text}],
                "isError": result.is_error,
            }
            if result.structured is not None:
                body["structuredContent"] = result.structured
        except Exception as error:  # a tool that failed is a result, not a protocol error
            body = {"content": [{"type": "text", "text": str(error)}], "isError": True}
        return body
