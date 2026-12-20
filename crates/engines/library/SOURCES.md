# Library provenance

The v1 snapshot is gitwide-cloud/amp-verse at `0312c7751c4af41de83697e278581619bbdf7c0e` (MIT). The inventories below list each copied file at this revision.

- [Storage, catalog, registry, preparation and dependencies](data/SOURCES.md)
- [Library search, columns and track sorting](src/search/SOURCES.md)

The engine adapter, API types, tests of the adapter and generation entry point are new. The data crate also contains the shared playlist and grid formats its validators require. It uses the standalone v1 DJ policy dependency for timeline checks. Neither crate starts an engine or contacts another engine.
