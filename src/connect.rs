//! Signing in to an Axion server and resuming a session on one, the same way
//! in every app.
//!
//! An app keeps two strings: the [`Pinned`] of each session (saved with the
//! session, to resume it offline) and a [`Pins`] book (kept across sign-outs,
//! so the modulus key pinned at the first sign-in is still checked at the
//! next one).

use std::collections::BTreeMap;

use proton_sdk::config::ProtonClientConfiguration;
use serde::{Deserialize, Serialize};

use crate::{Error, Pinned, Result, Server, ServerIdentity};

/// A fresh sign-in's way to an Axion server.
#[derive(Debug, Clone)]
pub struct Connection {
    /// The SDK configuration to sign in with.
    pub config: ProtonClientConfiguration,
    /// What to save with the session, and to [`Pins::remember`].
    pub pinned: Pinned,
    /// The server's name, as its operator set it.
    pub name: String,
}

/// A stored session's way back to its Axion server.
#[derive(Debug, Clone)]
pub struct Resumed {
    /// The SDK configuration to resume with.
    pub config: ProtonClientConfiguration,
    /// The session's pin, upgraded from a session saved before pins.
    pub pinned: Pinned,
}

/// Ask `server` who it is and build the configuration for a fresh sign-in.
///
/// `earlier` is what was pinned for this server before, from the session
/// being replaced or from [`Pins::get`]. When it holds a modulus key, a server
/// that now offers another one is refused with [`Error::ModulusKeyChanged`].
/// A pin for another server is ignored.
pub async fn connect(
    server: &Server,
    base: ProtonClientConfiguration,
    earlier: Option<&Pinned>,
) -> Result<Connection> {
    let identity = ServerIdentity::probe(server, &base).await?;
    let fingerprint = earlier
        .filter(|pinned| pinned.server == server.base_url())
        .and_then(Pinned::fingerprint);
    let config = identity.configure(base, fingerprint.as_deref())?;
    Ok(Connection {
        config,
        pinned: identity.pinned(),
        name: identity.name().to_owned(),
    })
}

/// Rebuild a stored session's configuration without contacting the server.
///
/// `saved` is the session's [`Pinned::encode`]. A session saved before pins
/// were kept (`None`) trusts no extra key, since it was made with Proton's
/// modulus, and keeps its public links on the server's own address. A pin for
/// another server is refused with [`Error::PinMismatch`].
pub fn resume(
    server: &Server,
    base: ProtonClientConfiguration,
    saved: Option<&str>,
) -> Result<Resumed> {
    let pinned = match saved {
        Some(saved) => Pinned::decode(saved)?,
        None => Pinned {
            server: server.base_url().to_owned(),
            modulus_key: None,
            public_link_base: server.origin().to_owned(),
        },
    };
    if pinned.server != server.base_url() {
        return Err(Error::PinMismatch);
    }
    let config = pinned.configure(base)?;
    Ok(Resumed { config, pinned })
}

/// The pins of every Axion server signed in to, by base URL. Kept across
/// sign-outs, so a later sign-in still checks the first modulus key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pins(BTreeMap<String, Pinned>);

impl Pins {
    /// Read a saved book. An unreadable one reads as empty: the next sign-in
    /// is then a first one again, which is what losing the book means anyway.
    pub fn decode(saved: &str) -> Self {
        serde_json::from_str(saved).unwrap_or_default()
    }

    pub fn encode(&self) -> String {
        serde_json::to_string(self).expect("plain strings serialize")
    }

    /// What was pinned for `server`.
    pub fn get(&self, server: &Server) -> Option<&Pinned> {
        self.0.get(server.base_url())
    }

    /// Keep a sign-in's pin. A pin without a modulus key never replaces one
    /// with a key: a server that stops offering its key is still checked
    /// against the old one.
    pub fn remember(&mut self, pinned: Pinned) {
        if pinned.modulus_key.is_none()
            && let Some(known) = self.0.get_mut(&pinned.server)
        {
            known.public_link_base = pinned.public_link_base;
            return;
        }
        self.0.insert(pinned.server.clone(), pinned);
    }

    /// Forget a server, after its operator confirmed a new key.
    pub fn forget(&mut self, server: &Server) -> Option<Pinned> {
        self.0.remove(server.base_url())
    }
}

impl Error {
    /// A short sentence for a sign-in screen, the same in every app.
    pub fn user_message(&self) -> &'static str {
        match self {
            Error::InvalidServer(_) => {
                "That isn’t a server address. It starts with https:// or http://."
            }
            Error::NotAxion(_) => "That server isn’t an Axion server.",
            Error::ModulusKeyChanged { .. } => {
                "This server’s sign-in key changed. Ask its operator before signing in."
            }
            Error::PinMismatch => "The saved Axion server couldn’t be read. Sign in again.",
            Error::Proton(_) | Error::Transport(_) | Error::Refused(_) => {
                "The server couldn’t be reached."
            }
            Error::Invalid(_) => "The server’s answer couldn’t be read.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ProtonClientConfiguration {
        ProtonClientConfiguration::new("external-drive-axion@0.0.0")
    }

    fn server(url: &str) -> Server {
        Server::parse(url).unwrap().unwrap()
    }

    fn pinned_at(url: &str, key: Option<&str>) -> Pinned {
        Pinned {
            server: server(url).base_url().to_owned(),
            modulus_key: key.map(str::to_owned),
            public_link_base: server(url).origin().to_owned(),
        }
    }

    #[test]
    fn a_session_from_before_pins_resumes_on_its_server_with_its_links() {
        let resumed = resume(&server("https://nas.example/api"), base(), None).unwrap();
        assert_eq!(resumed.config.base_url, "https://nas.example/api/");
        assert!(resumed.config.verification_base.is_none());
        assert_eq!(resumed.pinned.public_link_base, "https://nas.example");
    }

    #[test]
    fn a_pin_resumes_offline_and_never_verifies_with_proton() {
        let pinned = pinned_at("https://drive.example.org/", None);
        let resumed = resume(
            &server("https://drive.example.org/"),
            base(),
            Some(&pinned.encode()),
        )
        .unwrap();
        assert_eq!(resumed.config.base_url, "https://drive.example.org/");
        assert!(resumed.config.verification_base.is_none());
        assert_eq!(resumed.pinned, pinned);
    }

    #[test]
    fn a_pin_for_another_server_is_refused() {
        let other = pinned_at("https://elsewhere.example/", None);
        let error = resume(
            &server("https://nas.example/"),
            base(),
            Some(&other.encode()),
        );
        assert!(matches!(error, Err(Error::PinMismatch)));
    }

    #[test]
    fn the_pin_book_keeps_a_key_once_seen() {
        let mut pins = Pins::default();
        pins.remember(pinned_at("https://nas.example/", Some("KEY")));
        pins.remember(pinned_at("https://nas.example/", None));
        let saved = Pins::decode(&pins.encode());
        let pinned = saved.get(&server("https://nas.example/")).unwrap();
        assert_eq!(pinned.modulus_key.as_deref(), Some("KEY"));
        assert!(saved.get(&server("https://other.example/")).is_none());
    }

    #[test]
    fn an_unreadable_pin_book_is_empty() {
        assert_eq!(Pins::decode("not json"), Pins::default());
    }

    #[test]
    fn every_error_has_a_sentence() {
        assert_eq!(
            Error::PinMismatch.user_message(),
            "The saved Axion server couldn’t be read. Sign in again."
        );
        assert!(
            Error::NotAxion("x".into())
                .user_message()
                .contains("isn’t an Axion")
        );
    }
}
