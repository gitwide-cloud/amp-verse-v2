# AMP Verse add-on builder · native engine preview

## 1. Prompt to give your AI

Build the add-on described in my brief. Follow this guide exactly. Use only what it lists. Deliver the `.ampaddon` file(s), the source, the tests and a README with a 'Missing from the guide' section.

<!-- access -->
## 4. Rules for building with an AI

Use only the methods and permissions above. Omit anything missing and explain it under **Missing from the guide**. Request the minimum permissions and explain each one. Show a clear message for denied, rate_limited, timeout and not_installed. Never retry in a loop. Keep personal files, real media, keys and passwords out of packages. Use host settings for secrets only when supported. Run check and run --fake-core before delivery.

### Android deployment target

Android: your add-on runs on the user's server; its screens show on Android through the server.

Server relay support is pending in this preview. Native ZIP programs run on desktop and server only.

### Optional integrations

An add-on owns the actions it contributes to other modules. Declare the methods it exports, allowed callers, required engines and permissions. Calls always go through Core. A host must check the caller and its current grants on each call, including after an action was displayed.

The planned extension interface lets Add-on Manager register available actions with Core for supported menus. Generic menu contributions are pending. Do not invent manifest fields or rely on a custom button appearing in another module. Use only published methods and topics. Keep optional integrations separate from mandatory dependencies so the base feature works without a companion add-on.

## 5. Manifest reference

Package a ZIP with addon.json at its root, README.md, a 256×256 icon.png, bin/<platform>/ executables and LICENSES/ notices. Optional assets/ and web/ folders hold static files. Use relative slash-separated paths. Avoid symlinks, device names and duplicate names even across letter case.

- api is 1. id is community.publisher.name in lowercase letters and digits, up to 64 characters including dots. Plain IDs are reserved.
- name is the display name. title is the compact heading. description explains the purpose. publisher contains name and an optional url.
- Optional icon_letter requests one or two uppercase ASCII letters or digits for the launcher mark. Official marks take priority.
- version and min_app are semantic versions of the package and minimum host.
- provides lists kinds. Use ["engine"] for this preview. entry maps each supported platform to its relative executable path. web identifies the HTML entry if packaging screen.web assets.
- uses maps engine IDs to semantic version requirements, for example {"library":">=1"}. Only declare engines you require. Missing engines prevent installation.
- exports lists objects with name, params and reply JSON Schemas and a callers array of permitted engine IDs. An empty array keeps other engines out. defs holds reusable schema definitions.
- permissions lists objects such as {"name":"library.read","why":"Count your tracks."}. The user can revoke grants during execution.
- contributes is optional. Omit it while extension activation is pending.
- pack writes size_bytes and files. The latter maps every payload path except addon.json itself to sha256: followed by 64 lowercase hexadecimal digits.

### Match the user's skin

See the companion [skin builder guide](SKIN_BUILDER.md) for the meaning of each theme variable.

Declare custom colours with `"skin_tokens":[{"name":"--hot","from":"--amp-danger"},{"name":"--ink","from":"on:--amp-panel"}]`. Use unique variable names starting with two hyphens followed by ASCII letters, digits, underscores or hyphens. The `--amp-` prefix is reserved. Choose sources from the allowed list above. The optional `on:` prefix requests readable text over the source colour. Runtime delivery is pending.

For a web screen, list each layout part in the manifest. For example, use `"skin_parts":[{"name":"clock","about":"The clock in the corner"}]` and label that element `data-part="community.example.counter:clock"`. Replace the prefix with your own ID. Names must be unique and match `^[a-z][a-z0-9-]{0,30}$`.

The screen host is in development. When available, link `/_amp/kit.css` and `/_amp/skin.css`. Use the listed theme variables and kit classes for all surfaces, text and accents. Avoid fixed colours. Reserve `--amp-ok`, `--amp-warn`, `--amp-danger` and `--amp-info` for status messages. Test with Modern black, Light and Classic.

Only accept `amp:skin` messages from the parent window at the expected host origin. Apply the supplied `css`. Load a non-null `layout_url` in a stylesheet link for this screen and remove the old link when the value becomes null.

## 6. Protocol

Run from the install directory. The environment provides AMP_ADDON_ID, AMP_ADDON_API and AMP_ADDON_DATA. Read one UTF-8 JSON object per line on stdin and flush each reply on stdout. Put diagnostics on stderr without personal data. Malformed stdout ends the session.

```json
{"kind":"request","engine":"community.example.counter","id":0,"method":"hello","params":{"api":1,"app_version":"2.0.0-alpha.14","platform":"windows-x64","grants":["library.read"]}}
```

Reply with the exact parsed addon.json object under ok.manifest. The starter does this for you. After hello, choose unique outgoing IDs and correlate replies by ID. Never provide an origin.

```json
{"kind":"request","engine":"library","id":42,"method":"stats","params":{}}
{"kind":"reply","id":42,"error":{"code":"denied","message":"This add-on doesn't have permission: library.read"}}
{"kind":"subscribe","topics":["player.position"]}
{"kind":"announcement","engine":"player","topic":"player.position","seq":8,"data":{"seconds":1,"duration":60}}
{"kind":"unsubscribe","topics":["player.position"]}
```

Treat addons.grants announcements as a reason to recheck access. On stop, flush a reply with ok set to null and exit.

## 7. Packaging and checking

Install Rust stable and put amp-addon on PATH. From the parent directory run the following Windows PowerShell example. On Linux replace the executable paths with target/release/starter and package/bin/linux-x64/starter or the linux-arm64 equivalent, then use cp.

```powershell
amp-addon new community.example.starter --kind engine
Set-Location community.example.starter
cargo build --release
Copy-Item target/release/starter.exe package/bin/windows-x64/starter.exe
amp-addon pack package --out starter.ampaddon
amp-addon check starter.ampaddon
amp-addon run starter.ampaddon --fake-core --call ping '{}'
```

Expect {"alive":true}. The fixture creates a temporary profile with one generated song and silent output. It grants requested Library read and Player read/control permissions only. Run executes native code with your account's privileges. Only run trusted packages.
