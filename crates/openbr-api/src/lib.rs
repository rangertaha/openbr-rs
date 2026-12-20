//! The openbrd HTTP/JSON API: request and response types, and (with the
//! default `client` feature) an async client that talks to the daemon over
//! its Unix socket.
//!
//! Every route is under `/v1`. Within `v1`, fields may be added but are
//! never renamed, removed or retyped; the responses that stand alone carry
//! `schema_version`. The daemon serves the OpenAPI description at
//! `/v1/openapi.json`.
//!
//! ```no_run
//! # #[cfg(feature = "client")]
//! # async fn demo() -> Result<(), openbr_api::client::ClientError> {
//! use openbr_api::client::Client;
//! use openbr_api::{ImageInput, RecognizeRequest};
//!
//! let client = Client::new("/run/openbr/openbr.sock");
//! let bytes = std::fs::read("photo.jpg").unwrap();
//! let req = RecognizeRequest::new(ImageInput::from_bytes(&bytes));
//! for face in client.recognize(&req).await?.faces {
//!     println!("{:?} {:?}", face.decision, face.candidates.first());
//! }
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]

#[cfg(feature = "client")]
pub mod client;
mod types;

pub use types::*;

/// Default socket path of the system daemon.
pub const DEFAULT_SOCKET: &str = "/run/openbr/openbr.sock";
/// Route prefix.
pub const API_PREFIX: &str = "/v1";
/// The `schema_version` stand-alone responses carry.
pub const SCHEMA_VERSION: &str = "1";
