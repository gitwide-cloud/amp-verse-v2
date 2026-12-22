# Google Cast controller

Google receivers are configured explicitly under the Cast engine settings key `google`. The value is an object mapping each private IPv4 address to the independently verified SHA-256 fingerprint of its DER leaf certificate, 64 hexadecimal characters without separators. Load the settings before starting the engine. Up to 64 entries are accepted. Do not trust a fingerprint learned from an unauthenticated network lookup.

`cast.outputs` includes these entries as `google-<IPv4>`. The existing LocalUi methods `start`, `stop`, `set_delay` and `push_pcm` apply as for DLNA. The output ID uses the address, so changes to an address require updating the mapping and delay. No automatic Google discovery or enrollment is present.

The controller connects to TCP 8009, verifies the supplied pin and TLS handshake signatures, launches the Default Media Receiver, and loads the per-device 48 kHz stereo WAV feed. The control connection is encrypted. Media travels via LAN HTTP restricted to the selected source IP and a per-feed unpredictable URL. The controller accepts BUFFERING or PLAYING within nine seconds, handles heartbeat traffic and sends STOP for its receiver session on feed removal. A dropped control connection appears inactive on the next outputs query.

The in-memory receiver tests exercise framed request exchange, heartbeat handling, bounded decoding, certificate matching and session stop. Actual devices, firmware support for continuous WAV, mDNS, reconnection, and v1 receiver diagnostics remain unverified or pending.
