# tvlauncher Lite

A lightweight native Rust + SDL2 Russian Home screen for rooted LG webOS TVs. Supports **Jellyfin**, **YouTube (`org.bolli.youtube`)**, and **Lampa (CUB / `lampa.tv`)** only.

## Rules & Constraints
- Public repo: never commit LAN IPs, hostnames, tokens, emails, or real media content. Keep `jellyfin.json`, `youtube.json`, `lampa.json`, `fixtures/`, `build/`, `target/`, `dist/` untracked.
- Never set `RUSTFLAGS` in the environment (it overrides `.cargo/config.toml`).
- No TLS crate in the binary: HTTPS goes through the TV's `curl` (`src/net.rs`).
- All POSIX shell scripts (`takeover.sh`, `boot.sh`, `debloat.sh`, `install.sh`, `ipk/sync-to-system.sh`) must pass `sh -n` and `shellcheck -S warning -e SC2034,SC2048,SC3013 -s sh`.
- Over SSH, `luna-send` must end with `</dev/null`.
- CI runs `cargo fmt --check`, `cargo clippy --release --all-targets -- -D warnings`, `cargo test --release`, `shellcheck`, ARM build (`-Zbuild-std=std,panic_abort -Zbuild-std-features=panic_immediate_abort`), zero `p15` check, IPK build & verify, GitHub Release upload, and `feed/repo.json` publish.
- Lampa Favorites tab (`Избранное`) shows only favorite categories (excludes `history`), sorted newest first.
- All cover cards and full-screen backdrops must preserve aspect ratio via `gfx::cover_src`.
- Idle loop in `src/main.rs` sleeps with `SDL_WaitEventTimeout` until input, wake event, clock minute, snooze expiry, or 30s backdrop rotation.
