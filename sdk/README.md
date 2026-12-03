# Plugin SDKs

An Alexia plugin is an MCP server on stdio (protocol `2025-11-25`) that may also use the
`alexia/*` methods. These SDKs wrap both. The TypeScript one is `packages/sdk`.

| Folder | Language | Needs |
|---|---|---|
| `rust/alexia-sdk` | Rust, edition 2021 | `serde`, `serde_json`, `tokio` |
| `python` | Python 3.10 or newer | standard library only |

Both are licensed Apache-2.0 (see the `LICENSE` in each), and neither is part of another
workspace.

## Run the examples

Each ships a `hello` plugin that provides `demo.greet`. The hub requires a plugin's folder
to have the same name as its id.

1. Rust: `cargo build --release --manifest-path sdk/rust/alexia-sdk/Cargo.toml`. In a new
   folder, make `hello-rust/` with `examples/hello/plugin.json` and the built `hello.exe`
   (on macOS and Linux, `hello`; change `entry.run` to match).
2. Python: beside it, make `hello-python/` with `examples/hello/plugin.json`,
   `examples/hello/plugin.py` and a copy of the `alexia_sdk/` folder. `python` must be on
   PATH.
3. Set `ALEXIA_PLUGINS_DIR` to the new folder and run `alexia-hub tools`.

Tests:

```sh
cargo test --manifest-path sdk/rust/alexia-sdk/Cargo.toml
python -m unittest discover -s sdk/python/tests
```
