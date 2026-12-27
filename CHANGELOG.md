# Changelog

## [Unreleased]

## [0.5.0] — 2026-12-27

- Built on proton-sdk 0.20, whose types are part of this crate's API, so this
  is a new minor version. The SDK now refuses content its author did not sign.
  No code changed.

## [0.4.0] — 2026-12-25

- Built on proton-sdk 0.19, whose types are part of this crate's API, so this
  is a new minor version. No code changed.

## [0.3.0] — 2026-12-23

- Built on proton-sdk 0.18, whose types are part of this crate's API.
  `ProtonError::Transport` holds a `TransportError` that dereferences to
  `reqwest::Error`, and an error shared between callers keeps its kind.
- CI builds with `--locked` and checks advisories, licenses, documentation and
  semver.

## [0.2.0] — 2026-12-20

- Built on proton-sdk 0.17, which moves to rPGP 0.23 and with it to an ml-dsa
  without GHSA-hcp2-x6j4-29j7, GHSA-5x2r-hc65-25f9 and GHSA-h37v-hp6w-2pp8.
  The SDK's types are part of this crate's API, so this is a new minor
  version; no code changed.

## [0.1.4] — 2026-12-12

- `AxionSession::hide_album_skipping_blocked`: hide an album even when some
  of its photos are shared or cannot move. Those stay in the timeline and
  come back as `SkippedPhoto`s.
- `AxionSession::hidden_trash`: trashed photos of hidden albums, which
  Proton's trash listing leaves out.

## [0.1.3] — 2026-12-10

- Hidden albums (`features::HIDDEN_ALBUMS`): `AxionSession::hidden_albums`
  lists the albums Proton's listings leave out, and
  `AxionSession::set_album_hidden` hides an album or shows it again.

## [0.1.2] — 2026-12-09

The sign-in and resume every app had written for itself, written once.

- `connect(server, base, earlier)`: probe, check the key pinned earlier for
  the same server, and return the configuration, the `Pinned` to save and
  the server's name.
- `resume(server, base, saved)`: rebuild a session's configuration offline.
  A session saved before pins resumes without an extra key; a pin for
  another server is refused with the new `Error::PinMismatch`.
- `Pins`: each server's pin, kept across sign-outs. A pin without a key
  never replaces one with a key.
- `Error::user_message`: one sentence per error, for sign-in screens.
- `Server::port`.

## [0.1.1] — 2026-12-08

- `Pinned` (`ServerIdentity::pinned`): what an app keeps with a session on
  an Axion server. It resumes the session offline (`Pinned::configure`) and
  carries the modulus key trusted on first use (`Pinned::fingerprint`).

## [0.1.0] — 2026-12-08

First release. Replaces the server repository's unpublished `psh-client`.

- `Server`: address parsing; Proton's domains mean Proton.
- `ServerIdentity`: `axion/v1/server` probe (falls back to `x/v1` on older
  servers), `configure` with trust-on-first-use pinning of the SRP modulus
  key, and never a Proton human-verification page.
- `AxionSession`: event push and search indexes over `axion/v1` (or `x/v1`).
  The event stream now trusts the configuration's extra root certificates.
