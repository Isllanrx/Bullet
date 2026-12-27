# Third-party notices

Bullet's own source code is licensed under [MITNC-1.0](LICENSE). This file lists the third-party
components Bullet uses or depends on and the terms they come with.

## Rust crates

`bullet.exe` statically links open-source Rust crates from [crates.io](https://crates.io). Every crate in the
dependency graph uses a permissive license, except the Slint interface toolkit (below). The accepted set is
enforced in CI by `cargo deny` (see `deny.toml`). The counts cover every external package in `Cargo.lock`, for all
platforms, build and test dependencies included, so `bullet.exe` links fewer than that:

| License | Packages |
| --- | --- |
| MIT or Apache-2.0 available (alone or among the alternatives) | 573 |
| Unicode-3.0 (alone or combined with MIT or Apache-2.0) | 28 |
| Slint license expression | 13 |
| BSD-3-Clause, BSD-2-Clause | 10 |
| Zlib | 4 |
| ISC | 3 |
| BSL-1.0 | 3 |
| CDLA-Permissive-2.0 (Mozilla CA bundle via `webpki-roots`) | 2 |
| Apache-2.0 together with MIT or ISC | 2 |

For the exact list with versions and license texts, run:

```powershell
cargo deny list          # every crate and its license
cargo tree --edges normal --target x86_64-pc-windows-msvc
```

The Apache-2.0 and BSD licenses require their copyright notices to travel with binaries. Those notices are
included in each crate's source, which is available from crates.io at the versions pinned in `Cargo.lock`.

## Other components

| Component | Use | License |
| --- | --- | --- |
| [Slint](https://slint.dev) (`slint`, `i-slint-*`) | Draws Bullet's windows; linked into `bullet.exe` | Slint Royalty-free License 2.0 (chosen from `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`); attribution is the "Made with Slint" badge on the project page |
| [Inno Setup](https://jrsoftware.org/isinfo.php) | Builds the Windows installer | Inno Setup License (permissive) |
| Inno Setup messages for Chinese (Simplified, Traditional), Vietnamese, Indonesian, Romanian, Greek and Hindi (`installer/Languages/`, from the Inno Setup source repository, official and user-contributed) | Installer text in those languages | Inno Setup License (permissive) |
| `relay-worker` dev tooling (`wrangler`, `typescript`, `@cloudflare/workers-types`) | Build and deploy only; not shipped to users | MIT / Apache-2.0 |

## Other projects

No source code from other skin tools is included, and no third-party injector is shipped. Where Bullet needed
behaviour documented by GPL-licensed work, it reimplements that behaviour independently.

The Windows installer also ships `tools\bullet_launcher.exe` and `tools\bullet_bridge.dll`, built from the
optional private module. Their dependencies are not part of this repository's `Cargo.lock` and are not counted
above.

## Trademarks

League of Legends and Riot Games are trademarks or registered trademarks of Riot Games, Inc. Bullet is not
affiliated with, endorsed or sponsored by Riot Games.
