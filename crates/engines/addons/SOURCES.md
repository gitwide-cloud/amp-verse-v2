# Add-on package sources

The relative path checks in `src/package.rs` adapt `crates/amp-plugin/src/lib.rs` (`relative`) and the archive validation rules in `apps/amp-player/src/third_party/package.rs` (`archive`) from the read-only v1 snapshot `0fac8215437ecb67e30db11a33e37196da96c168`. The v2 manifest, reserved filenames, cross-platform path conflicts and permission validation follow issue #17.
