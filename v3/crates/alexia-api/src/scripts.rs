// SPDX-License-Identifier: AGPL-3.0-only
//! The script API and incoming webhooks: filled in by P7-38.

use std::sync::Arc;

use axum::Router;

use crate::Api;

pub(crate) fn routes() -> Router<Arc<Api>> {
    Router::new()
}
