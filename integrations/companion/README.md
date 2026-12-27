# AMP Verse for Bitfocus Companion

This optional connection module runs in Companion. AMP Verse installers do not include it. It targets the Node 22 Companion runtime with module API 2.0.4. Use Node 22.22.x for local packaging.

## Install the module from Remote

On the host, open **Remote → Bitfocus Companion**. Download the AMP Verse .tgz and import it in Companion under **Modules → Import module package**. Enter the displayed URL, certificate and the path to a dedicated private key on the controller. Copy the connection variable **amp_pairing_key** into Remote and select **Pair and allow control**. Only the public key goes to the host.

## Install from source

1. In this directory, run `npm ci --ignore-scripts` and `npm test`.
2. Set Companion's developer modules directory to the parent `integrations` directory, restart Companion and add the AMP Verse connection. Use a Companion release supporting module API 2.0.
3. Supply an existing dedicated Ed25519 PKCS#8 PEM private key in a file outside the checkout. Only the Companion service account should have read access. Use mode 0600 on Unix. On Windows, restrict the file ACL to that account. The module cannot check the Windows ACL. The file must be accessible without an interactive passphrase. Never paste a private key into Companion or the method console.
4. Run `node public-key.js <absolute-path-to-key>` locally. This prints the public device key and device ID. Keep the file path on the Companion machine.
5. In the AMP Verse host's local method console run `server.pair_start {}`. Keep its certificate and listener address. Run `server.pair_finish` with the one-time code and the helper's public `device_key`. Verify that the returned device ID matches the helper output. Enable it separately with `server.allow_companion` using that device ID and `on: true`.
6. In Companion set the endpoint to `wss://<host>:<listener-port>/api`, paste the exact Base64 DER certificate from the trusted host and enter the absolute private key file path. Use a reachable LAN address if the listener reports a wildcard address. Access is LAN-only. The server certificate must match the pin and the name `ampverse.local`. Replace a pin only after verifying the new certificate on the host.

## Use the actions

Leave the target device blank to run an action on the host. To forward a command, enable `server.accept_commands` with `on: true` on the paired client and enter its device ID in the button's target field. A successful forwarded command confirms queue acceptance. The client must poll before the command expires. Guest session actions require the Remote engine.

Player cue positions are in seconds, rounded to milliseconds. Guest sessions initially allow requests only. Enable other switches individually.

Connections open on demand. The module signs each request, expects one reply and does not retry an uncertain result. Check the destination before repeating an action after a timeout. The ready status confirms local configuration. A successful action confirms server access.

To disable this connection turn its Companion grant off on the host. For a lost or replaced key, revoke the device and pair a different key.
