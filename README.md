# axion-client

Client for **Axion**'s own API, on top of
[`proton-sdk`](https://crates.io/crates/proton-sdk).

Axion is a self-hosted, end-to-end encrypted drive server. It speaks Proton's
Drive API for files, photos and sharing, so apps keep using `proton-sdk` and
`proton-drive-rs` against it. Axion is **not** made by or affiliated with
Proton AG.

## Two APIs, kept apart

| | Where | Who calls it |
|---|---|---|
| **Proton Drive API** | `auth/`, `core/`, `drive/` on any server that speaks it (Proton's, or Axion's) | `proton-sdk`, `proton-drive-rs` |
| **Axion API** | `/axion/v1/*`, only on Axion servers | this crate, nothing else |

`proton-sdk` never calls `/axion/v1`, and this crate never re-implements a
Proton endpoint. An app that should not know about Axion simply does not
depend on this crate: the Proton apps compile it in only behind an `axion`
cargo feature.

## What it does

- **`Server`** reads an address as a person types it. Proton's own
  addresses parse to `None`, so they stay on the Proton path.
- **`ServerIdentity::probe`** asks `GET axion/v1/server` before sign-in:
  product, version, instance name, public-link origin, and the key the
  server signs its own SRP modulus with, if it has one.
- **`ServerIdentity::configure`** turns that into a
  `ProtonClientConfiguration`: the server's base URL, its modulus key
  trusted, and no human-verification page (Axion has none, and its
  challenge tokens must never go to Proton's).
- **`AxionSession`** carries the calls a signed-in session makes: event push
  (`axion/v1/events/stream`) and search-index sync.

## Trust: the SRP modulus key

The SRP modulus decides how strong the password proof is. Proton's clients
accept only a modulus signed by Proton's key. An Axion server may generate its
own modulus and sign it with its own key, which it publishes in
`axion/v1/server`.

That key is **trusted on first use**: store
`identity.modulus_key().map(|k| k.fingerprint())` with the session after the
first sign-in and pass it to `configure` from then on. A server that later
presents another key, or none, fails with `Error::ModulusKeyChanged`. Operators
print the fingerprint with `psh modulus key --fingerprint`, so a careful user
can compare it before the first sign-in.

## Older servers

Servers from before `/axion/v1` are still recognised through `x/v1`. They
never report a modulus key.

## License

MIT
