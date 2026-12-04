# alexia-sdk (Python)

Write an Alexia plugin in Python 3.10 or newer. Standard library only. Apache-2.0.

```python
from alexia_sdk import Plugin, Result

plugin = Plugin("my-plugin", "0.1.0")

@plugin.tool("greet", "Greet someone by name.", {"type": "object"})
async def greet(ctx, arguments):
    return Result(f"Hello, {arguments.get('who', 'you')}.")

plugin.run()
```

`ctx` offers `settings`, `status`, `kv_get`, `kv_set`, `insert`, `select`, `capability`,
`answers`, `progress` and `sample`. stdout is the wire; `print` goes to stderr while the
plugin runs.

A plugin is a folder named after its id, holding `plugin.json` and the code: see
`examples/hello`. Install this package (`pip install .`) for the `python` on your PATH, or
copy `alexia_sdk/` into the plugin folder.

Tests: `python -m unittest discover -s tests`
