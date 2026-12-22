# Desktop update source

Adapted crates/amp-updater/src/release.rs from gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e. Retained version parsing and both tests. Added alpha ordering and exact Windows asset and digest checks. The v1 portable ZIP replacement helper is incompatible with the installed Tauri app. Windows uses its edition-specific NSIS installer.
