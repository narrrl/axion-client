//! Axion's own calls on a signed-in session: event push, search indexes and
//! hidden albums.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::{Stream, StreamExt};
use proton_sdk::ProtonError;
use proton_sdk::http::ApiHttpClient;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::{Error, Result};

/// Feature names from the `Axion` list of `axion/v1/capabilities` this
/// crate has calls for.
pub mod features {
    pub const SEARCH_INDEXES: &str = "search-indexes";
    pub const ACCOUNT_PROFILE: &str = "account-profile";
    pub const EVENTS_STREAM: &str = "events-stream";
    pub const SIGNUP: &str = "signup";
    pub const MAIL: &str = "mail";
    pub const HIDDEN_ALBUMS: &str = "hidden-albums";
}

/// `axion/v1/capabilities` as the server describes itself.
#[derive(Debug, Clone, Deserialize)]
pub struct Capabilities {
    #[serde(rename = "Server")]
    pub server: String,
    #[serde(rename = "Version")]
    pub version: String,
    /// Milestones of the Proton Drive API this server implements, e.g.
    /// `drive.sharing`.
    #[serde(rename = "Proton", default)]
    pub proton: Vec<String>,
    /// Axion's own features, e.g. `events-stream` (see [`features`]).
    #[serde(rename = "Axion", default)]
    pub axion: Vec<String>,
    /// The flat list older servers send (`x.`-prefixed for their own).
    #[serde(rename = "Features", default)]
    features: Vec<String>,
}

impl Capabilities {
    /// Whether the server offers Axion feature `name` (see [`features`]).
    pub fn supports(&self, name: &str) -> bool {
        self.axion.iter().any(|f| f == name)
            || self
                .features
                .iter()
                .any(|f| f.strip_prefix("x.") == Some(name))
    }
}

/// One synced search index, without its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchIndexInfo {
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Revision")]
    pub revision: i64,
    /// Bytes of content.
    #[serde(rename = "Size")]
    pub size: i64,
    #[serde(rename = "ModifyTime")]
    pub modify_time: i64,
}

/// The user's search indexes and the server's limits.
#[derive(Debug, Clone, Deserialize)]
pub struct SearchIndexes {
    #[serde(rename = "Indexes")]
    pub indexes: Vec<SearchIndexInfo>,
    /// Largest content one index may hold, in bytes.
    #[serde(rename = "MaxSize")]
    pub max_size: usize,
    /// Most indexes one user may keep.
    #[serde(rename = "MaxCount")]
    pub max_count: usize,
}

#[derive(Debug, Deserialize)]
struct SearchIndexResponse {
    #[serde(rename = "Index")]
    index: SearchIndexInfo,
    #[serde(rename = "Data")]
    data: String,
}

#[derive(Debug, Serialize)]
struct PutSearchIndexRequest {
    #[serde(rename = "Revision")]
    revision: i64,
    #[serde(rename = "Data")]
    data: String,
}

#[derive(Debug, Deserialize)]
struct PutSearchIndexResponse {
    #[serde(rename = "Index")]
    index: SearchIndexInfo,
}

/// A hidden album, as `axion/v1/photos/volumes/{volume}/albums/hidden`
/// lists it (the server's `AlbumSummary`, upstream `AlbumResponseDto`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HiddenAlbum {
    #[serde(rename = "VolumeID")]
    pub volume_id: String,
    #[serde(rename = "LinkID")]
    pub link_id: String,
    #[serde(rename = "PhotoCount", default)]
    pub photo_count: i64,
}

#[derive(Debug, Deserialize)]
struct HiddenAlbumsPage {
    #[serde(rename = "Albums")]
    albums: Vec<HiddenAlbum>,
    #[serde(rename = "AnchorID", default)]
    anchor_id: Option<String>,
    #[serde(rename = "More", default)]
    more: bool,
}

#[derive(Debug, Serialize)]
struct AlbumHiddenRequest {
    #[serde(rename = "Hidden")]
    hidden: bool,
    #[serde(rename = "SkipBlocked", skip_serializing_if = "std::ops::Not::not")]
    skip_blocked: bool,
}

/// `axion/v1/volumes/{volume}/trash/hidden`, in Proton's trash shape.
#[derive(Debug, Deserialize)]
struct TrashListing {
    #[serde(rename = "Trash", default)]
    trash: Vec<ShareTrash>,
}

#[derive(Debug, Deserialize)]
struct ShareTrash {
    #[serde(rename = "LinkIDs", default)]
    link_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct AlbumHiddenResponse {
    #[serde(rename = "Skipped", default)]
    skipped: Vec<SkippedPhoto>,
}

/// A photo that [`AxionSession::hide_album_skipping_blocked`] left in the
/// timeline. It was taken out of the album.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SkippedPhoto {
    #[serde(rename = "LinkID")]
    pub link_id: String,
    /// `shared`, `name-conflict` or `no-timeline-name`; apps should accept
    /// others.
    #[serde(rename = "Reason")]
    pub reason: String,
}

impl SkippedPhoto {
    /// The photo is shared or has a public link.
    pub fn is_shared(&self) -> bool {
        self.reason == "shared"
    }
}

/// A watched volume has new events: pull
/// `v2/volumes/{volume_id}/events/{cursor}` as after polling
/// `volumes/{volume_id}/events/latest`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VolumeEventNotice {
    #[serde(rename = "VolumeID")]
    pub volume_id: String,
    #[serde(rename = "EventID")]
    pub event_id: String,
}

/// A signed-in session on an Axion server, with its own calls.
#[derive(Clone)]
pub struct AxionSession {
    http: ApiHttpClient,
    capabilities: Capabilities,
    /// `axion/v1`, or `x/v1` on servers from before it.
    prefix: &'static str,
}

impl std::fmt::Debug for AxionSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AxionSession")
            .field("capabilities", &self.capabilities)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

impl AxionSession {
    /// Ask the session's server for its capabilities. `None` when it has
    /// none, as Proton itself.
    pub async fn connect(http: &ApiHttpClient) -> Result<Option<Self>> {
        for prefix in ["axion/v1", "x/v1"] {
            match http
                .get::<Capabilities>(&format!("{prefix}/capabilities"))
                .await
            {
                Ok(capabilities) => {
                    return Ok(Some(Self {
                        http: http.clone(),
                        capabilities,
                        prefix,
                    }));
                }
                Err(ProtonError::Api(_)) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(None)
    }

    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Whether the server offers Axion feature `name` (see [`features`]).
    pub fn supports(&self, name: &str) -> bool {
        self.capabilities.supports(name)
    }

    fn path(&self, rest: &str) -> String {
        format!("{}/{rest}", self.prefix)
    }

    // ---- Search indexes -----------------------------------------------------

    /// The user's indexes, without content, and the limits.
    pub async fn search_indexes(&self) -> Result<SearchIndexes> {
        Ok(self.http.get(&self.path("search-indexes")).await?)
    }

    /// One index and its content, or `None` when it does not exist.
    pub async fn search_index(&self, name: &str) -> Result<Option<(SearchIndexInfo, Vec<u8>)>> {
        match self
            .http
            .get::<SearchIndexResponse>(&self.path(&format!("search-indexes/{name}")))
            .await
        {
            Ok(response) => {
                let data = BASE64
                    .decode(response.data)
                    .map_err(|e| Error::Invalid(e.to_string()))?;
                Ok(Some((response.index, data)))
            }
            Err(ProtonError::Api(error))
                if error.http_status == 404 || error.http_status == 422 =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Write an index. `revision` is the one last read, 0 to create it; a
    /// stale revision fails with code `2000`, and the caller re-reads and
    /// merges.
    pub async fn put_search_index(
        &self,
        name: &str,
        revision: i64,
        data: &[u8],
    ) -> Result<SearchIndexInfo> {
        let response: PutSearchIndexResponse = self
            .http
            .put(
                &self.path(&format!("search-indexes/{name}")),
                &PutSearchIndexRequest {
                    revision,
                    data: BASE64.encode(data),
                },
            )
            .await?;
        Ok(response.index)
    }

    /// Delete an index, only if still at `revision` when given.
    pub async fn delete_search_index(&self, name: &str, revision: Option<i64>) -> Result<()> {
        let path = match revision {
            Some(revision) => self.path(&format!("search-indexes/{name}?Revision={revision}")),
            None => self.path(&format!("search-indexes/{name}")),
        };
        let _: serde_json::Value = self.http.delete(&path).await?;
        Ok(())
    }

    // ---- Hidden albums -------------------------------------------------------

    /// Every hidden album of photos volume `volume`. Proton's own listings
    /// leave them out, so this is the only way to find them; their photos
    /// are read through Proton's calls by ID as usual.
    pub async fn hidden_albums(&self, volume: &str) -> Result<Vec<HiddenAlbum>> {
        let mut albums = Vec::new();
        let mut anchor: Option<String> = None;
        loop {
            let mut path = self.path(&format!("photos/volumes/{volume}/albums/hidden"));
            if let Some(anchor) = &anchor {
                path.push_str(&format!("?AnchorID={anchor}"));
            }
            let page: HiddenAlbumsPage = self.http.get(&path).await?;
            albums.extend(page.albums);
            match page.anchor_id {
                Some(next) if page.more && anchor.as_ref() != Some(&next) => anchor = Some(next),
                _ => return Ok(albums),
            }
        }
    }

    /// Hide album `album` of photos volume `volume`, or show it again.
    ///
    /// The server moves its photos out of the timeline and out of albums
    /// that are not hidden; showing puts them back in the timeline. Setting
    /// the value the album already has does nothing, so a retry is safe. A
    /// shared album, or one holding a shared photo, is refused until it is
    /// unshared.
    pub async fn set_album_hidden(&self, volume: &str, album: &str, hidden: bool) -> Result<()> {
        let _: serde_json::Value = self
            .http
            .put(
                &self.path(&format!("photos/volumes/{volume}/albums/{album}/hidden")),
                &AlbumHiddenRequest {
                    hidden,
                    skip_blocked: false,
                },
            )
            .await?;
        Ok(())
    }

    /// The trashed photos of hidden albums in volume `volume`, as link IDs.
    /// Proton's trash listing leaves them out. Restore and delete them with
    /// Proton's calls; a restored one goes back into its hidden album.
    pub async fn hidden_trash(&self, volume: &str) -> Result<Vec<String>> {
        const PAGE: usize = 150;
        let mut links = Vec::new();
        for page in 0..100 {
            let path = self.path(&format!(
                "volumes/{volume}/trash/hidden?Page={page}&PageSize={PAGE}"
            ));
            let listing: TrashListing = self.http.get(&path).await?;
            let count: usize = listing.trash.iter().map(|share| share.link_ids.len()).sum();
            links.extend(listing.trash.into_iter().flat_map(|share| share.link_ids));
            if count < PAGE {
                break;
            }
        }
        Ok(links)
    }

    /// Hide album `album` of photos volume `volume`, leaving out photos
    /// that cannot be hidden instead of refusing.
    ///
    /// A shared photo, or one that cannot move into the album, is taken out
    /// of the album and stays in the timeline; those come back here, so the
    /// app can say so. A shared album is still refused. A server older than
    /// this request ignores it and answers as [`set_album_hidden`]
    /// (refusing when a photo blocks), with nothing skipped.
    ///
    /// [`set_album_hidden`]: Self::set_album_hidden
    pub async fn hide_album_skipping_blocked(
        &self,
        volume: &str,
        album: &str,
    ) -> Result<Vec<SkippedPhoto>> {
        let reply: AlbumHiddenResponse = self
            .http
            .put(
                &self.path(&format!("photos/volumes/{volume}/albums/{album}/hidden")),
                &AlbumHiddenRequest {
                    hidden: true,
                    skip_blocked: true,
                },
            )
            .await?;
        Ok(reply.skipped)
    }

    // ---- Event push ---------------------------------------------------------

    /// Notices for `volumes` (at most 32), until the stream is dropped.
    ///
    /// The first notice per volume after each (re)connect names its current
    /// latest event, so a notice can repeat an ID the app already has; treat
    /// each as "pull if your cursor differs". Transport failures reconnect
    /// with backoff; an expired access token is refreshed through the SDK.
    /// A refusal (unknown volume, lost access) ends the stream with
    /// [`Error::Refused`].
    pub fn event_stream(&self, volumes: Vec<String>) -> EventStream {
        let (sender, receiver) = mpsc::channel(64);
        let task = tokio::spawn(run_stream(self.http.clone(), self.prefix, volumes, sender));
        EventStream { receiver, task }
    }
}

/// Notices from [`AxionSession::event_stream`]. Dropping it closes the
/// connection.
#[derive(Debug)]
pub struct EventStream {
    receiver: mpsc::Receiver<Result<VolumeEventNotice>>,
    task: tokio::task::JoinHandle<()>,
}

impl Stream for EventStream {
    type Item = Result<VolumeEventNotice>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.receiver.poll_recv(cx)
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const MIN_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// A plain HTTP client that trusts what the session's configuration trusts.
fn stream_client(http: &ApiHttpClient) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().connect_timeout(Duration::from_secs(10));
    for pem in &http.config().extra_root_certificates {
        for certificate in reqwest::Certificate::from_pem_bundle(pem)? {
            builder = builder.add_root_certificate(certificate);
        }
    }
    Ok(builder.build()?)
}

async fn run_stream(
    http: ApiHttpClient,
    prefix: &'static str,
    volumes: Vec<String>,
    sender: mpsc::Sender<Result<VolumeEventNotice>>,
) {
    let client = match stream_client(&http) {
        Ok(client) => client,
        Err(error) => {
            let _ = sender.send(Err(error)).await;
            return;
        }
    };
    let config = http.config();
    let url = format!(
        "{}/{prefix}/events/stream?Volumes={}",
        config.base_url.trim_end_matches('/'),
        volumes.join(",")
    );
    let mut backoff = MIN_BACKOFF;
    let mut refreshed = false;
    loop {
        let token = http.current_tokens().await.access_token;
        let response = client
            .get(&url)
            .header("x-pm-appversion", &config.app_version)
            .header("x-pm-uid", http.session_id().as_str())
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "text/event-stream")
            .send()
            .await;
        match response {
            Ok(response) if response.status().is_success() => {
                backoff = MIN_BACKOFF;
                refreshed = false;
                if !forward(response, &sender).await {
                    return;
                }
                // The server ended the stream (after an hour, or because the
                // session ended); reconnect.
                continue;
            }
            Ok(response) if response.status() == 401 && !refreshed => {
                // Any authenticated SDK call refreshes the tokens on a 401.
                refreshed = true;
                let _ = http
                    .get::<serde_json::Value>(&format!("{prefix}/capabilities"))
                    .await;
                continue;
            }
            Ok(response) if response.status() == 429 || response.status().is_server_error() => {
                tracing::debug!(status = %response.status(), "event stream unavailable");
            }
            Ok(response) => {
                let _ = sender
                    .send(Err(Error::Refused(response.status().as_u16())))
                    .await;
                return;
            }
            Err(error) => tracing::debug!(%error, "event stream transport error"),
        }
        if sender.is_closed() {
            return;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

/// Forward a response's `volume` frames. `false` once nobody listens.
async fn forward(
    response: reqwest::Response,
    sender: &mpsc::Sender<Result<VolumeEventNotice>>,
) -> bool {
    let mut body = response.bytes_stream();
    let mut buffer = String::new();
    while let Some(chunk) = body.next().await {
        let Ok(chunk) = chunk else {
            return !sender.is_closed();
        };
        buffer.push_str(&String::from_utf8_lossy(&chunk).replace('\r', ""));
        while let Some(end) = buffer.find("\n\n") {
            let frame: String = buffer.drain(..end + 2).collect();
            if let Some(notice) = parse_frame(&frame)
                && sender.send(Ok(notice)).await.is_err()
            {
                return false;
            }
        }
    }
    !sender.is_closed()
}

/// A `volume` frame's notice; `None` for comments and other events.
fn parse_frame(frame: &str) -> Option<VolumeEventNotice> {
    let mut event = None;
    let mut data = String::new();
    for line in frame.lines() {
        if let Some(value) = line.strip_prefix("event:") {
            event = Some(value.trim());
        } else if let Some(value) = line.strip_prefix("data:") {
            data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    (event == Some("volume"))
        .then(|| serde_json::from_str(&data).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_parse_and_comments_are_skipped() {
        let notice = parse_frame("event: volume\ndata: {\"VolumeID\":\"v\",\"EventID\":\"e\"}\n\n");
        assert_eq!(
            notice,
            Some(VolumeEventNotice {
                volume_id: "v".into(),
                event_id: "e".into()
            })
        );
        assert_eq!(parse_frame(":\n\n"), None);
        assert_eq!(parse_frame("event: other\ndata: {}\n\n"), None);
    }

    #[test]
    fn features_read_from_either_list() {
        let new: Capabilities = serde_json::from_str(
            r#"{"Server":"axion","Version":"1","Proton":["drive.tree"],"Axion":["events-stream"]}"#,
        )
        .unwrap();
        assert!(new.supports(features::EVENTS_STREAM));
        assert!(!new.supports(features::MAIL));
        let old: Capabilities = serde_json::from_str(
            r#"{"Server":"proton-drive-selfhosted","Version":"0","Features":["drive.tree","x.events-stream"]}"#,
        )
        .unwrap();
        assert!(old.supports(features::EVENTS_STREAM));
        assert!(!old.supports("drive.tree"));
    }

    #[test]
    fn hidden_album_pages_parse() {
        let page: HiddenAlbumsPage = serde_json::from_str(
            r#"{"Code":1000,"Albums":[{"Locked":false,"LastActivityTime":1,"PhotoCount":2,"LinkID":"a","VolumeID":"v","ShareID":null,"CoverLinkID":null}],"AnchorID":"a","More":false}"#,
        )
        .unwrap();
        assert_eq!(
            page.albums,
            [HiddenAlbum {
                volume_id: "v".into(),
                link_id: "a".into(),
                photo_count: 2
            }]
        );
        assert!(!page.more);
        assert_eq!(
            serde_json::to_string(&AlbumHiddenRequest {
                hidden: true,
                skip_blocked: false
            })
            .unwrap(),
            r#"{"Hidden":true}"#
        );
        assert_eq!(
            serde_json::to_string(&AlbumHiddenRequest {
                hidden: true,
                skip_blocked: true
            })
            .unwrap(),
            r#"{"Hidden":true,"SkipBlocked":true}"#
        );
        let reply: AlbumHiddenResponse =
            serde_json::from_str(r#"{"Code":1000,"Skipped":[{"LinkID":"p","Reason":"shared"}]}"#)
                .unwrap();
        assert!(reply.skipped[0].is_shared());
        let old: AlbumHiddenResponse = serde_json::from_str(r#"{"Code":1000}"#).unwrap();
        assert!(old.skipped.is_empty());
        let trash: TrashListing = serde_json::from_str(
            r#"{"Code":1000,"Trash":[{"ShareID":"s","LinkIDs":["a","b"],"ParentIDs":["p",null]}]}"#,
        )
        .unwrap();
        assert_eq!(trash.trash[0].link_ids, ["a", "b"]);
    }
}
