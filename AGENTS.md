# tvlauncher Lite

A standalone lightweight native Rust + SDL2 Russian Home screen for rooted LG webOS TVs (`vlad-sumkin/tvlauncher-lite`). Supports **Jellyfin**, **YouTube (`org.bolli.youtube`)**, and **Lampa (CUB / `lampa.tv`)** only. No upstream sync and no `debloat` feature.

## Rules & Constraints
- Public repo: never commit LAN IPs, hostnames, tokens, emails, or real media content. Keep `jellyfin.json`, `youtube.json`, `lampa.json`, `fixtures/`, `build/`, `target/`, `dist/` untracked.
- Never set `RUSTFLAGS` in the environment (it overrides `.cargo/config.toml`).
- No TLS crate in the binary: HTTPS goes through the TV's `curl` (`src/net.rs`).
- All POSIX shell scripts (`takeover.sh`, `boot.sh`, `install.sh`, `ipk/sync-to-system.sh`) must pass `sh -n` and `shellcheck -S warning -e SC2034,SC2048,SC3013 -s sh`.
- Over SSH, `luna-send` must end with `</dev/null`.
- CI (`.github/workflows/build.yml`) runs `cargo fmt --check`, `cargo clippy --release --all-targets -- -D warnings`, `cargo test --release`, `shellcheck`, `early-test.sh`, ARM build (`-Zbuild-std=std,panic_abort`), zero `p15` check, IPK build & verify, GitHub Release upload, and `feed/repo.json` publish to `vlad-sumkin/tvlauncher-lite`.

## Architecture Notes
- Home opens on the topmost non-empty row at `col = 0` (`Продолжить в Jellyfin` when present). `Продолжить в Lampa` fetches CUB `history/list?page=1&group=card` (capped at 15 items, strictly sorted by `watched_at` desc with localized watch dates, refreshed on focus gain/relaunch), falling back to `history` entries in `bookmarks/dump` only if `history/list` fails or is empty.
- Lampa Favorites tab (`Избранное`, `lampa`) shows only favorite categories (excludes `history`), sorted newest first; Lampa Trends tab (`Тренды / Новинки`, `lampa-trends`) fetches keyless CUB catalog shelves (`https://tmdb.cub.best/...` with mirror fallback) in ranking order.
- All cover cards and full-screen backdrops preserve aspect ratio via `gfx::cover_src`. Cover textures are sized to card dimensions (`260×390` portrait, `424×240` landscape).
- Library tabs keep only visible rows in `Page::cards`, decode at most 2 posters per frame, debounce `lib.pics` fetches by 180 ms while moving focus, batch up to 4 same-host HTTPS downloads per `curl -K -` (`next` + `output`) with TMDB mirror fallback, and bound shared disk cache via `net::prune_shared_cache` (120 posters, 24 backdrops).
- Cold start pre-populates apps/inputs from `cache/apps.json` and `cache/inputs.json`; focus gain & relaunch refresh launch lists asynchronously via `fetch_launch_lists` (with wake event).
- Jellyfin uses a 400 ms TCP reachability probe and shared 45 s offline cooldown (`OFFLINE_UNTIL`) so asleep servers don't stall background threads; explicit refresh/sign-in clears it.
- On TV, `WINDOWEVENT_HIDDEN` / `WINDOWEVENT_FOCUS_LOST` suspends rendering and frees heavy 1080p backdrop & library VRAM until `WINDOWEVENT_FOCUS_GAINED` / `relaunch()`.
- Lampa Favorites surfaces custom CUB bookmark folders (`Сериалы`, `Фильмы`, etc.) as shelves after built-in categories, sorted by item count desc then name asc; `history` stays excluded.
- Settings → «О системе» shows image cache size and offers «Очистить кэш изображений» (clears `.img` files and in-memory textures without touching auth or JSON lists).
- 30s Home backdrop rotation uses a slow seamless dissolve (`bg_slow = true`) without dipping through `BG`.
- Idle loop in `src/main.rs` sleeps with `SDL_WaitEventTimeout` until input, wake event, clock minute, snooze expiry, library picture debounce, or 30s backdrop rotation.
