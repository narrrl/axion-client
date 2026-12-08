//! What an Axion server says about itself before anyone signs in, and the
//! client configuration that follows from it.

use proton_sdk::ProtonError;
use proton_sdk::config::ProtonClientConfiguration;
use proton_sdk::crypto::PublicKey;
use proton_sdk::http::get_unauthenticated;
use serde::{Deserialize, Serialize};

use crate::server::Server;
use crate::{Error, Result};

/// The product name an Axion server reports in `axion/v1/server`.
pub const PRODUCT: &str = "Axion";

/// The API an Axion server speaks besides its own: Proton's Drive API.
pub const API: &str = "proton-drive";

/// What servers released before `axion/v1` call themselves in
/// `x/v1/capabilities`.
const LEGACY_SERVER_NAMES: [&str; 2] = ["axion", "proton-drive-selfhosted"];

/// `GET axion/v1/server`: unauthenticated, and outside the app-version check.
#[derive(Debug, Deserialize)]
struct ServerResponse {
    #[serde(rename = "Product")]
    product: String,
    #[serde(rename = "Api", default)]
    api: Option<String>,
    #[serde(rename = "Version")]
    version: String,
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "ModulusKey", default)]
    modulus_key: Option<String>,
    #[serde(rename = "PublicLinkBase", default)]
    public_link_base: Option<String>,
}

/// `GET x/v1/capabilities` on servers from before `axion/v1`.
#[derive(Debug, Deserialize)]
struct LegacyCapabilities {
    #[serde(rename = "Server")]
    server: String,
    #[serde(rename = "Version")]
    version: String,
}

/// `GET x/v1/instance` on servers from before `axion/v1`.
#[derive(Debug, Deserialize)]
struct LegacyInstance {
    #[serde(rename = "Name")]
    name: String,
}

/// The key an Axion server signs its own SRP modulus with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModulusKey {
    armored: String,
    fingerprint: String,
}

impl ModulusKey {
    /// Parse an armored public key and take its fingerprint.
    pub fn from_armored(armored: &str) -> Result<Self> {
        let key = PublicKey::from_armored(armored)
            .map_err(|e| Error::Invalid(format!("modulus key: {e}")))?;
        Ok(Self {
            armored: armored.to_owned(),
            fingerprint: key.fingerprint(),
        })
    }

    pub fn armored(&self) -> &str {
        &self.armored
    }

    /// Uppercase hex, as `gpg` and `psh modulus key --fingerprint` print it.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
}

/// What an app keeps with a session on an Axion server: enough to resume it
/// offline, and the modulus key it trusted on first use.
///
/// [`encode`](Self::encode) gives a string to store as it is; later sign-ins
/// pass [`fingerprint`](Self::fingerprint) to [`ServerIdentity::configure`]
/// so a changed key is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pinned {
    /// The server's base URL.
    pub server: String,
    /// The armored key the server's own SRP modulus is signed with, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulus_key: Option<String>,
    /// Where the server serves public links.
    pub public_link_base: String,
}

impl Pinned {
    pub fn encode(&self) -> String {
        serde_json::to_string(self).expect("plain strings serialize")
    }

    pub fn decode(saved: &str) -> Result<Self> {
        let pinned: Self = serde_json::from_str(saved)
            .map_err(|e| Error::Invalid(format!("saved server: {e}")))?;
        Server::parse(&pinned.server)?
            .ok_or_else(|| Error::InvalidServer("a saved Axion server is Proton's".into()))?;
        if let Some(key) = &pinned.modulus_key {
            ModulusKey::from_armored(key)?;
        }
        Ok(pinned)
    }

    /// The fingerprint of the pinned modulus key.
    pub fn fingerprint(&self) -> Option<String> {
        self.modulus_key
            .as_deref()
            .and_then(|key| ModulusKey::from_armored(key).ok())
            .map(|key| key.fingerprint().to_owned())
    }

    /// The SDK configuration for this server, built from `base` without
    /// contacting it, as [`ServerIdentity::configure`] would.
    pub fn configure(&self, base: ProtonClientConfiguration) -> Result<ProtonClientConfiguration> {
        let server = Server::parse(&self.server)?
            .ok_or_else(|| Error::InvalidServer("a saved Axion server is Proton's".into()))?;
        let mut config = base.with_base_url(server.base_url());
        config.verification_base = None;
        if let Some(key) = &self.modulus_key {
            config = config.with_trusted_modulus_key(key);
        }
        Ok(config)
    }
}

/// An Axion server, as it describes itself.
#[derive(Debug, Clone)]
pub struct ServerIdentity {
    server: Server,
    version: String,
    name: String,
    modulus_key: Option<ModulusKey>,
    public_link_base: String,
}

impl ServerIdentity {
    /// Ask `server` who it is, using `base`'s app version, user agent and
    /// root certificates. Fails with [`Error::NotAxion`] when it answers but
    /// is not an Axion server.
    ///
    /// Servers released before `axion/v1` are recognised through
    /// `x/v1/capabilities`; they never report a modulus key.
    pub async fn probe(server: &Server, base: &ProtonClientConfiguration) -> Result<Self> {
        let config = base.clone().with_base_url(server.base_url());
        match get_unauthenticated::<ServerResponse>(&config, "axion/v1/server").await {
            Ok(response) => Self::from_response(server, response),
            Err(ProtonError::Api(_)) => Self::probe_legacy(server, &config).await,
            Err(error) => Err(error.into()),
        }
    }

    fn from_response(server: &Server, response: ServerResponse) -> Result<Self> {
        if response.product != PRODUCT {
            return Err(Error::NotAxion(format!(
                "{server} calls itself {:?}",
                response.product
            )));
        }
        if let Some(api) = &response.api
            && api != API
        {
            return Err(Error::NotAxion(format!("{server} speaks {api:?}")));
        }
        let modulus_key = response
            .modulus_key
            .filter(|key| !key.trim().is_empty())
            .map(|key| ModulusKey::from_armored(&key))
            .transpose()?;
        Ok(Self {
            server: server.clone(),
            version: response.version,
            name: response.name,
            modulus_key,
            public_link_base: response
                .public_link_base
                .filter(|base| !base.is_empty())
                .map(|base| base.trim_end_matches('/').to_owned())
                .unwrap_or_else(|| server.origin().to_owned()),
        })
    }

    async fn probe_legacy(server: &Server, config: &ProtonClientConfiguration) -> Result<Self> {
        let not_axion = || Error::NotAxion(format!("{server} does not answer as Axion"));
        let capabilities =
            match get_unauthenticated::<LegacyCapabilities>(config, "x/v1/capabilities").await {
                Ok(capabilities) => capabilities,
                Err(ProtonError::Api(_)) => return Err(not_axion()),
                Err(error) => return Err(error.into()),
            };
        if !LEGACY_SERVER_NAMES.contains(&capabilities.server.as_str()) {
            return Err(not_axion());
        }
        let name = get_unauthenticated::<LegacyInstance>(config, "x/v1/instance")
            .await
            .map_or_else(|_| PRODUCT.to_owned(), |instance| instance.name);
        Ok(Self {
            server: server.clone(),
            version: capabilities.version,
            name,
            modulus_key: None,
            public_link_base: server.origin().to_owned(),
        })
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    /// The server software's version.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The instance's name as its operator set it; "Axion" unless renamed.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The key the server signs its own SRP modulus with, when it has one.
    /// `None` means it uses Proton's modulus, which the SDK always trusts.
    pub fn modulus_key(&self) -> Option<&ModulusKey> {
        self.modulus_key.as_ref()
    }

    /// Where the server serves public links, for
    /// `ProtonDriveClient::with_public_link_base`.
    pub fn public_link_base(&self) -> &str {
        &self.public_link_base
    }

    /// `base` pointed at this server: its base URL, its modulus key trusted,
    /// and human verification left with no page (Axion has none, and its
    /// tokens must never go to Proton's).
    ///
    /// `pinned` is the modulus-key fingerprint remembered from the first
    /// sign-in. When it is given and the server now presents another key, or
    /// none, this fails with [`Error::ModulusKeyChanged`]: trust on first
    /// use, so a server that swaps its key cannot quietly get a weaker
    /// modulus accepted. Store [`ModulusKey::fingerprint`] with the session
    /// after the first successful sign-in.
    pub fn configure(
        &self,
        base: ProtonClientConfiguration,
        pinned: Option<&str>,
    ) -> Result<ProtonClientConfiguration> {
        let served = self.modulus_key.as_ref().map(ModulusKey::fingerprint);
        if let Some(pinned) = pinned
            && !served.is_some_and(|served| served.eq_ignore_ascii_case(pinned))
        {
            return Err(Error::ModulusKeyChanged {
                pinned: pinned.to_owned(),
                served: served.map(str::to_owned),
            });
        }
        let mut config = base.with_base_url(self.server.base_url());
        config.verification_base = None;
        if let Some(key) = &self.modulus_key {
            config = config.with_trusted_modulus_key(key.armored());
        }
        Ok(config)
    }

    /// What to keep with the session after the first successful sign-in,
    /// to reach this server again without asking it: see [`Pinned`].
    pub fn pinned(&self) -> Pinned {
        Pinned {
            server: self.server.base_url().to_owned(),
            modulus_key: self
                .modulus_key
                .as_ref()
                .map(|key| key.armored().to_owned()),
            public_link_base: self.public_link_base().to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        Server::parse("https://nas.example/api/").unwrap().unwrap()
    }

    fn response(product: &str) -> ServerResponse {
        ServerResponse {
            product: product.to_owned(),
            api: Some(API.to_owned()),
            version: "1.2.3".to_owned(),
            name: "Home".to_owned(),
            modulus_key: None,
            public_link_base: None,
        }
    }

    #[test]
    fn only_axion_is_accepted() {
        assert!(ServerIdentity::from_response(&server(), response("Axion")).is_ok());
        assert!(matches!(
            ServerIdentity::from_response(&server(), response("Other")),
            Err(Error::NotAxion(_))
        ));
    }

    #[test]
    fn public_links_default_to_the_servers_origin() {
        let identity = ServerIdentity::from_response(&server(), response("Axion")).unwrap();
        assert_eq!(identity.public_link_base(), "https://nas.example");
        let mut with_base = response("Axion");
        with_base.public_link_base = Some("https://share.example/".to_owned());
        let identity = ServerIdentity::from_response(&server(), with_base).unwrap();
        assert_eq!(identity.public_link_base(), "https://share.example");
    }

    #[test]
    fn configure_points_at_the_server_and_never_at_proton_verification() {
        let identity = ServerIdentity::from_response(&server(), response("Axion")).unwrap();
        let config = identity
            .configure(
                ProtonClientConfiguration::new("external-drive-test@1.0.0-stable")
                    .with_verification_base("https://verify.proton.me/"),
                None,
            )
            .unwrap();
        assert_eq!(config.base_url, "https://nas.example/api/");
        assert_eq!(config.verification_base(), None);
        assert!(config.trusted_modulus_keys.is_empty());
    }

    #[test]
    fn a_pinned_key_must_still_be_served() {
        let identity = ServerIdentity::from_response(&server(), response("Axion")).unwrap();
        let config = ProtonClientConfiguration::new("external-drive-test@1.0.0-stable");
        assert!(matches!(
            identity.configure(config, Some("ABCDEF")),
            Err(Error::ModulusKeyChanged { served: None, .. })
        ));
    }

    #[test]
    fn a_pin_round_trips_and_configures_offline() {
        let identity = ServerIdentity {
            server: server(),
            version: "1".into(),
            name: "Home".into(),
            modulus_key: None,
            public_link_base: "https://nas.example".into(),
        };
        let pinned = identity.pinned();
        let decoded = Pinned::decode(&pinned.encode()).unwrap();
        assert_eq!(decoded, pinned);
        assert_eq!(decoded.fingerprint(), None);
        let config = decoded
            .configure(ProtonClientConfiguration::new("external-drive-test@1.0.0"))
            .unwrap();
        assert_eq!(config.base_url, server().base_url());
        assert!(config.verification_base.is_none());
    }

    #[test]
    fn a_pin_on_proton_or_garbage_is_refused() {
        let proton = Pinned {
            server: "https://drive-api.proton.me/".into(),
            modulus_key: None,
            public_link_base: "https://drive.proton.me".into(),
        };
        assert!(Pinned::decode(&proton.encode()).is_err());
        assert!(Pinned::decode("{").is_err());
    }
}
