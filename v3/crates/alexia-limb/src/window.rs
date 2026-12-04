// SPDX-License-Identifier: AGPL-3.0-only
//! The hub's window on this computer: a listener on 127.0.0.1 whose every connection is carried
//! to the hub over the mesh (alexia-mesh window.rs). Its port and this process's id go in
//! `<limb>/window.json`, as the hub writes its own, so the desktop app can show the hub's chats.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;

use alexia_mesh::node::Node;
use alexia_mesh::DeviceId;
use serde_json::json;
use tokio::net::TcpListener;

/// Serves until the task is dropped. The file is removed by the caller on the way out.
pub async fn serve(node: Arc<Node>, hub: DeviceId, file: PathBuf) {
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await {
        Ok(l) => l,
        Err(e) => return tracing::warn!("the hub's window has no port here ({e})"),
    };
    let Ok(at) = listener.local_addr() else {
        return;
    };
    let said = json!({ "port": at.port(), "pid": std::process::id() }).to_string();
    if let Err(e) = std::fs::write(&file, said) {
        return tracing::warn!("the hub's window was not announced ({e})");
    }
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            continue;
        };
        let (node, hub) = (node.clone(), hub.clone());
        tokio::spawn(async move {
            match node.dial_window(&hub).await {
                Ok(link) => alexia_mesh::window::tunnel(link, tcp).await,
                Err(e) => tracing::info!("the hub's window is not reachable: {e}"),
            }
        });
    }
}
