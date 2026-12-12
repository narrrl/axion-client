//! Client for **Axion**'s own API.
//!
//! Axion is a self-hosted, end-to-end encrypted drive server. For files,
//! photos and sharing it speaks Proton's Drive API, so apps use
//! [`proton-sdk`](https://crates.io/crates/proton-sdk) and `proton-drive-rs`
//! against it unchanged. Axion is not made by or affiliated with Proton AG,
//! and its own endpoints are not part of Proton's API: they all live under
//! `/axion/v1/`, and this crate is the only thing that calls them.
//!
//! - [`Server`] reads a server address as a person types it. Proton's own
//!   addresses parse to `None`, so they keep the Proton path.
//! - [`ServerIdentity::probe`] asks `axion/v1/server` before sign-in, and
//!   [`ServerIdentity::configure`] turns the answer into a
//!   `ProtonClientConfiguration`: the server's base URL, its SRP modulus key
//!   (pinned on first use), and no human-verification page.
//! - [`AxionSession`] carries the calls a signed-in session can make: event
//!   push, search-index sync and hidden albums.
//!
//! ```no_run
//! # async fn demo() -> Result<(), axion_client::Error> {
//! use axion_client::{Server, ServerIdentity};
//! use proton_sdk::config::ProtonClientConfiguration;
//!
//! let base = ProtonClientConfiguration::new("external-drive-example@1.0.0-stable");
//! let Some(server) = Server::parse("https://drive.example.org")? else {
//!     return Ok(()); // Proton: nothing to do
//! };
//! let identity = ServerIdentity::probe(&server, &base).await?;
//! let pinned: Option<&str> = None; // remembered from the first sign-in
//! let config = identity.configure(base, pinned)?;
//! // Sign in with `config`, then store
//! // `identity.modulus_key().map(|k| k.fingerprint())` with the session.
//! # let _ = config;
//! # Ok(()) }
//! ```

mod connect;
mod identity;
mod server;
mod session;

pub use connect::{Connection, Pins, Resumed, connect, resume};
pub use identity::{API, ModulusKey, PRODUCT, Pinned, ServerIdentity};
pub use server::Server;
pub use session::{
    AxionSession, Capabilities, EventStream, HiddenAlbum, SearchIndexInfo, SearchIndexes,
    SkippedPhoto, VolumeEventNotice, features,
};

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The address is not one this client can use.
    #[error("not a server address ({0})")]
    InvalidServer(String),
    /// The server answered, but not as Axion.
    #[error("not an Axion server: {0}")]
    NotAxion(String),
    /// The server's SRP modulus key is not the one pinned at the first
    /// sign-in. Someone may be impersonating it, or its operator replaced
    /// the key; compare fingerprints with the operator before trusting it.
    #[error(
        "the server's sign-in key changed (pinned {pinned}, now {})",
        served.as_deref().unwrap_or("none")
    )]
    ModulusKeyChanged {
        pinned: String,
        served: Option<String>,
    },
    /// A saved session's pin is for another server than the session's.
    #[error("the saved pin is for another server")]
    PinMismatch,
    /// The API call failed; see the SDK error.
    #[error(transparent)]
    Proton(#[from] proton_sdk::ProtonError),
    /// A plain HTTP request (the event stream) failed at the transport level.
    #[error("event stream: {0}")]
    Transport(#[from] reqwest::Error),
    /// The server refused the event stream (bad volume, no access).
    #[error("event stream refused with HTTP {0}")]
    Refused(u16),
    /// The server sent data this client does not understand.
    #[error("invalid response: {0}")]
    Invalid(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
