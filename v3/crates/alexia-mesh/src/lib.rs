// SPDX-License-Identifier: AGPL-3.0-only
//! The mesh: the hub and its limbs paired over connect, the link between them, and presence.

pub mod control;
mod error;
pub mod link;
pub mod node;
pub mod ops;
pub mod pair;
pub mod phone;
pub mod presence;
pub mod qr;
mod types;
pub mod vitals;
pub mod voice;
pub mod window;
pub mod wol;

pub use error::*;
pub use types::*;
