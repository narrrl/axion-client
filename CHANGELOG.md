# Changelog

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
