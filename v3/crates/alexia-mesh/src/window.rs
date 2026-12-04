// SPDX-License-Identifier: AGPL-3.0-only
//! The hub's window on another computer: one TCP connection carried over a mesh [`Link`] as
//! base64 lines. The limb listens on 127.0.0.1 and dials WINDOW_PATH for each connection; the
//! hub connects each link to its own window port. HTTP, keep-alive and streamed answers pass
//! through untouched, and the window's own Host check and token still apply at the hub.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::link::Link;

/// Bytes read per line: 64 KiB is about 87 KiB of base64, far under the link's 16 MiB line.
const CHUNK: usize = 64 * 1024;

/// Pump `tcp` and `link` into each other until either side closes; then both are closed.
pub async fn tunnel(link: Link, tcp: TcpStream) {
    let Link { mut rx, tx, closed } = link;
    let _close = closed.clone().drop_guard();
    let (mut r, mut w) = tcp.into_split();
    let up = async {
        let mut buf = vec![0u8; CHUNK];
        loop {
            let n = match r.read(&mut buf).await {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            if tx.send(STANDARD.encode(&buf[..n])).await.is_err() {
                return;
            }
        }
    };
    let down = async {
        while let Some(line) = rx.recv().await {
            let Ok(bytes) = STANDARD.decode(line) else {
                tracing::warn!("the window link sent a line that is not base64; closing it");
                return;
            };
            if w.write_all(&bytes).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        () = closed.cancelled() => {}
        () = up => {}
        () = down => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    /// Two ends of one link, as the mesh would join them: one side's close reaches the other
    /// as the end of its lines, after every line before it.
    fn pair() -> (Link, Link) {
        let (a_tx, b_rx) = mpsc::channel(64);
        let (b_tx, a_rx) = mpsc::channel(64);
        let end = |rx, tx| Link {
            rx,
            tx,
            closed: CancellationToken::new(),
        };
        (end(a_rx, a_tx), end(b_rx, b_tx))
    }

    #[tokio::test]
    async fn bytes_cross_both_ways_and_a_close_ends_it() {
        // The "hub window": echoes what it reads, uppercased.
        let window = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let window_at = window.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = window.accept().await.unwrap();
            let mut buf = [0u8; 5];
            s.read_exact(&mut buf).await.unwrap();
            s.write_all(&buf.to_ascii_uppercase()).await.unwrap();
        });
        // The limb's listener and the app's connection to it.
        let near = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut app = TcpStream::connect(near.local_addr().unwrap())
            .await
            .unwrap();
        let (accepted, _) = near.accept().await.unwrap();
        let (limb, hub) = pair();
        tokio::spawn(tunnel(limb, accepted));
        tokio::spawn(tunnel(hub, TcpStream::connect(window_at).await.unwrap()));
        app.write_all(b"hello").await.unwrap();
        let mut got = Vec::new();
        app.read_to_end(&mut got).await.unwrap();
        assert_eq!(
            got, b"HELLO",
            "the answer arrives, then the window's close ends the app's connection"
        );
    }
}
