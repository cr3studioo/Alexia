# SPDX-License-Identifier: Apache-2.0
"""Drives the example plugin the way the hub does: JSON lines on stdio."""

import json
import queue
import subprocess
import sys
import threading
import unittest
from pathlib import Path

PLUGIN = Path(__file__).resolve().parents[1] / "examples" / "hello" / "plugin.py"


class Roundtrip(unittest.TestCase):
    def setUp(self):
        self.child = subprocess.Popen(
            [sys.executable, str(PLUGIN)], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        self.lines = queue.Queue()
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.reader.start()

    def tearDown(self):
        self.child.kill()
        self.child.wait(timeout=60)
        self.reader.join(timeout=60)
        self.child.stdin.close()
        self.child.stdout.close()

    def _read(self):
        for line in self.child.stdout:
            self.lines.put(line)

    def send(self, message):
        self.child.stdin.write(json.dumps({"jsonrpc": "2.0", **message}).encode() + b"\n")
        self.child.stdin.flush()

    def read(self):
        return json.loads(self.lines.get(timeout=60))

    def greet(self, settings):
        """Calls greet, answers the settings request, returns the tool's response."""
        self.send(
            {
                "id": 7,
                "method": "tools/call",
                "params": {"name": "greet", "arguments": {"who": "Sam"}},
            }
        )
        asked = self.read()
        self.assertEqual(asked["method"], "alexia/settings/get")
        self.send({"id": asked["id"], "result": {"settings": settings}})
        return self.read()

    def test_initialize_answers_2025_11_25(self):
        self.send({"id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}})
        answer = self.read()
        self.assertEqual(answer["id"], 1)
        self.assertEqual(answer["result"]["protocolVersion"], "2025-11-25")
        self.assertEqual(answer["result"]["serverInfo"]["name"], "hello-python")

    def test_tools_list_has_meta_provides(self):
        self.send({"id": "a", "method": "tools/list", "params": {}})
        answer = self.read()
        self.assertEqual(answer["id"], "a")
        tool = answer["result"]["tools"][0]
        self.assertEqual(tool["name"], "greet")
        self.assertEqual(tool["_meta"]["alexia/provides"], ["demo.greet"])

    def test_tools_call_greets(self):
        answer = self.greet({"greeting": "Hello", "tone": "plain", "exclaim": False})
        self.assertEqual(answer["id"], 7)
        self.assertEqual(answer["result"]["content"][0]["text"], "Hello, Sam.")
        self.assertFalse(answer["result"]["isError"])

    def test_settings_get_round_trip(self):
        answer = self.greet({"greeting": "Ahoj", "tone": "formal", "exclaim": True})
        self.assertEqual(answer["result"]["content"][0]["text"], "Ahoj, Sam. A pleasure!")

    def test_unknown_method_is_method_not_found(self):
        self.send({"id": 3, "method": "nothing/here"})
        answer = self.read()
        self.assertEqual(answer["id"], 3)
        self.assertEqual(answer["error"]["code"], -32601)


if __name__ == "__main__":
    unittest.main()
