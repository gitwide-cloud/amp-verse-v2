# Server transport

The TLS listener, JSON Lines framing, peer-address handoff through Core and client pin checks are new. No v1 source file was copied into this module. The owner-only Windows permissions helper follows the existing v2 Genius secret-store pattern.

- [rustls configuration](https://docs.rs/rustls/0.23.35/rustls/struct.ConfigBuilder.html) uses the ring provider, TLS 1.3 and the normal certificate verifier. The client trusts the supplied certificate alone, checks the ampverse.local DNS name, and compares the exact leaf DER before transmitting a request.
- [rcgen](https://docs.rs/rcgen/0.13.2/rcgen/fn.generate_simple_self_signed.html) creates a private identity on first use. Server TLS identity files live in the local profile under secrets/server-tls and must stay out of backups. The unit tests use fresh memory-only identities.
- The verified pairing channel must deliver the original base64 DER pin. A fingerprint presented by an untrusted endpoint cannot establish trust. Device authentication and revocation belong to server.incoming.
- The transport accepts one JSON line per connection and replies with one serialized Outcome. Both lines have a 1 MiB payload limit. The listener accepts up to 32 active connections. Handshake and first request are limited to ten seconds each, with a 125-second overall deadline.
