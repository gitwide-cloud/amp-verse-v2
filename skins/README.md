# AMP Verse skin library

In Settings → Look, choose **Get more skins** to browse these packages. Choose **Import and use** to download and apply one. To install from a file, select **Import skin** and browse to the downloaded package.

- [Aces United](aces-united.ampskin) uses Dodger blue and white on deep blue.
- [Aces United Light](aces-united-light.ampskin) uses white pages for projectors.

## Publishing a skin

Follow the [skin builder guide](../docs/SKIN_BUILDER.md). Add the package here as `<id>.ampskin` and include its id, name, author, version, description, exact byte size and lowercase SHA-256 in [index.json](index.json). Use a unique id. Update the version, size and digest when replacing a package. The app reads the catalog on demand from the main branch. It verifies the downloaded bytes before handing the package to the same importer used for local files.

This importer supports theme colors, approved component styles and local PNG, JPEG and WebP backgrounds. The rendered stylesheet including embedded images must fit in 1 MiB. Classic Winamp files import palette colors. They do not replace the player's controls.
