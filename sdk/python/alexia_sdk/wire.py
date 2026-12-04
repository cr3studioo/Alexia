# SPDX-License-Identifier: Apache-2.0
"""JSON-RPC 2.0 over stdio: one UTF-8 message per line, stdout is the wire."""

import asyncio
import json
import sys

PROTOCOL_VERSION = "2025-11-25"
PARSE_ERROR = -32700
METHOD_NOT_FOUND = -32601
INVALID_PARAMS = -32602
INTERNAL_ERROR = -32603


class RpcError(Exception):
    def __init__(self, code: int, message: str):
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message


class Wire:
    """Bytes in, bytes out: the console's encoding never touches the wire."""

    def __init__(self):
        self._in = sys.stdin.buffer
        self._out = sys.stdout.buffer
        self._pending = {}
        self._next = 0

    async def readline(self) -> bytes:
        # A thread, because asyncio cannot read a stdin pipe on every Windows loop.
        return await asyncio.get_running_loop().run_in_executor(None, self._in.readline)

    def send(self, message: dict) -> None:
        line = json.dumps({"jsonrpc": "2.0", **message}, separators=(",", ":"))
        self._out.write(line.encode("utf-8") + b"\n")
        self._out.flush()

    async def request(self, method: str, params: dict):
        self._next += 1
        request_id = self._next
        future = asyncio.get_running_loop().create_future()
        self._pending[request_id] = future
        try:
            self.send({"id": request_id, "method": method, "params": params})
            return await future
        finally:
            self._pending.pop(request_id, None)

    def resolve(self, message: dict) -> None:
        future = self._pending.get(message.get("id"))
        if future is None or future.done():
            return
        error = message.get("error")
        if error is None:
            future.set_result(message.get("result"))
        else:
            future.set_exception(
                RpcError(error.get("code", INTERNAL_ERROR), error.get("message", ""))
            )
