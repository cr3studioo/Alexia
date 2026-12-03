# alexia-sdk (Rust)

Write an Alexia plugin in Rust. Depends on `serde`, `serde_json` and `tokio`. Apache-2.0.

`Plugin::new`, then `Plugin::tool` for each tool, then `Plugin::run` inside a tokio runtime.
Each handler gets a `Ctx` offering `settings`, `status`, `kv_get`, `kv_set`, `insert`,
`select`, `capability`, `answers`, `progress` and `sample`. stdout is the wire: log with
`eprintln!`. A whole plugin is in `examples/hello`.

## Run the example under Alexia

```sh
cargo build --release
```

Make a folder named `hello-rust` in your plugins folder and put in it
`examples/hello/plugin.json` and the built binary (`hello.exe` in the target folder). On
macOS and Linux the binary is `hello`: change `entry.run` to match.

Tests: `cargo test`
