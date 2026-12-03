// SPDX-License-Identifier: AGPL-3.0-only
//! Imports: filled in by P7-37.

use std::sync::Arc;

use axum::Router;

use crate::Api;

pub(crate) fn routes() -> Router<Arc<Api>> {
    Router::new()
}
