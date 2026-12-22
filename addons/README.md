# Building catalog packages

Use a separate staging folder for each platform. Put the package manifest, README, icon, licenses and runtime files there. Include only the current platform in `entry` and place its built executable under `bin/<platform>/`. Keep source files, build caches and credentials out of staging.

For example, to check a Linux x64 Lab build, run these commands with the output outside staging.

```sh
amp-addon pack stage --out lab-2.0.0-linux-x64.ampaddon --catalog-id lab
amp-addon check lab-2.0.0-linux-x64.ampaddon --catalog-id lab
```

The expected ID must match the package and be recognized by the host. Check prints JSON metadata to standard output and warnings to standard error. These commands never run the package. The catalog flag authorizes no installation. The host must verify the signed index, the release artifact digest, the manifest and the files before treating a package as official.

Community builders use ordinary `pack` and `check`. Local imports reject catalog IDs even if the package was built with the catalog flag.
