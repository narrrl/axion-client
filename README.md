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
- **`connect`** and **`resume`** are sign-in and session restore in one
  call each, the same in every app: `connect` probes, checks the key pinned
  earlier and returns the `Pinned` to save with the session; `resume`
  rebuilds the configuration offline from that `Pinned`, and refuses one
  saved for another server.
- **`Pins`** remembers each server's pin across sign-outs, so a later
  sign-in is still checked against the first key.
- **`Error::user_message`** is the sentence a sign-in screen shows.
- **`AxionSession`** carries the calls a signed-in session makes: event push
  (`axion/v1/events/stream`), search-index sync, and hidden albums
  (`hidden_albums`, `set_album_hidden`).

## Trust: the SRP modulus key

The SRP modulus decides how strong the password proof is. Proton's clients
accept only a modulus signed by Proton's key. An Axion server may generate its
own modulus and sign it with its own key, which it publishes in
`axion/v1/server`.

That key is **trusted on first use**. Keep a `Pins` book, pass
`pins.get(&server)` to `connect`, and `pins.remember(connection.pinned)`
after the sign-in:

```rust
let server = axion_client::Server::parse(address)?.expect("Proton otherwise");
let connection = axion_client::connect(&server, base, pins.get(&server)).await?;
// sign in with connection.config, then:
pins.remember(connection.pinned.clone());
save(session, connection.pinned.encode(), pins.encode());
// later, offline:
let resumed = axion_client::resume(&server, base, Some(&saved_pin))?;
```
 A server that later
presents another key, or none, fails with `Error::ModulusKeyChanged`. Operators
print the fingerprint with `psh modulus key --fingerprint`, so a careful user
can compare it before the first sign-in.

## Older servers

Servers from before `/axion/v1` are still recognised through `x/v1`. They
never report a modulus key.

## License

MIT
