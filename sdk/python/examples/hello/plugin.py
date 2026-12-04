# SPDX-License-Identifier: Apache-2.0
"""A whole plugin: one tool that provides demo.greet."""

import sys
from pathlib import Path

# In this repository the SDK is two folders up. Elsewhere, pip install it or copy
# alexia_sdk/ beside this file.
sys.path.append(str(Path(__file__).resolve().parents[2]))

from alexia_sdk import Plugin, Result  # noqa: E402

plugin = Plugin("hello-python", "0.1.0")


@plugin.tool(
    "greet",
    "Greet someone by name. Use when the user introduces themselves or says hello.",
    {
        "type": "object",
        "properties": {"who": {"type": "string", "description": "The name to greet."}},
        "required": ["who"],
    },
    meta={"alexia/provides": ["demo.greet"]},
)
async def greet(ctx, arguments):
    settings = await ctx.settings()
    who = arguments.get("who", "")
    greeting = settings.get("greeting", "Hello")
    tone = settings.get("tone", "warm")
    if tone == "formal":
        said = f"{greeting}, {who}. A pleasure"
    elif tone == "plain":
        said = f"{greeting}, {who}"
    else:
        said = f"{greeting}, {who} — good to see you"
    return Result(said + ("!" if settings.get("exclaim") else "."))


if __name__ == "__main__":
    plugin.run()
