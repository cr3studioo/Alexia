// SPDX-License-Identifier: AGPL-3.0-only
//! The iPhone's core (D-P5-3): the same mesh code as every other device, a limb-role node and a
//! small store in one [`Phone`], and a C ABI of five functions for Swift (P5-11).

pub mod ffi;
mod phone;

pub use phone::*;
