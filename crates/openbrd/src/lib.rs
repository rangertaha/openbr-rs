//! openbrd: a face recognition service on a Unix socket.
//!
//! It keeps identities, their faces and galleries in a SQLite store,
//! recognizes faces in images and videos against them, and serves an
//! HTTP/JSON API (`/v1`, described at `/v1/openapi.json`) to the `openbr`
//! command line, the `openbr-mcp` agent server and other clients. Every
//! recognition query and every change to identities is written to an audit
//! log with the caller's user id.

#![warn(missing_docs)]

pub mod config;
pub mod ctx;
pub mod engines;
pub mod error;
pub mod jobs;
pub mod routes;
pub mod server;
pub mod state;
pub mod testing;

/// The OpenAPI 3.1 description served at `/v1/openapi.json`.
pub const OPENAPI: &str = include_str!("../openapi.json");

pub use state::AppState;
