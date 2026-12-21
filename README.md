> **Форк `vlad-sumkin/tvlauncher`** (автосинхронизация с `Mokto/tvlauncher`):
> - Полная русская локализация интерфейса и экранная клавиатура RU/EN (ЙЦУКЕН / QWERTY).
> - Поддержка сторонних клиентов **Bolli YouTube** (`org.bolli.youtube`) и **Litefin** (`org.litefin.app`) с выбором приложения в настройках.
> - Полная интеграция **Lampa (`lampa.tv`)** через CUB API: вход по коду, строка «Продолжить в Lampa», вкладка «Lampa» с закладками/историей и глобальный поиск. Для открытия карточек в Lampa подключите мост [`docs/lampa-bridge.js`](docs/lampa-bridge.js).
> - Репозиторий Homebrew Channel: `https://raw.githubusercontent.com/vlad-sumkin/tvlauncher/feed/repo.json`

# tvlauncher

**A native Home screen and media player for rooted LG webOS TVs.**

Press Home to pick up where you left off on Jellyfin or Plex, see what’s on live TV, or launch an app. tvlauncher puts them on one remote-friendly screen with an Android TV-style layout. Written in Rust, it draws through LG’s SDL2 and OpenGL ES stack without a browser or WebView.

[**Download a release**](https://github.com/Mokto/tvlauncher/releases) · [Installation and rollback](#install-on-your-tv) · [Screenshots](#screenshots) · [User and developer guide](docs/guide.md)

![tvlauncher Home with a movie backdrop, Continue watching cards with progress bars, and an app row](docs/home.png)

*Desktop simulator with real movie and TV titles, generated artwork and fictional watch history. Developed on an LG C1 running webOS 6.5.3; other models and webOS versions are unverified.*

## What you can do

- **Make Home yours.** Pin, reorder or hide apps, switch HDMI inputs, and choose which tabs appear, in what order, for each profile. Use the D-pad to move around and hold OK for an item’s menu. The Magic Remote’s pointer stays off; a click acts as OK.
- **Browse Jellyfin and Plex without opening another app.** Open a movie or episode from Continue watching to choose **Resume** or **From the start**, with Resume focused by default. On a Manager profile, hold OK to snooze a Continue watching card for a day, a week or a month. Use the magnifying glass to the left of Home to find titles across your visible libraries. The heading shows your query as you type, with live poster results even when the servers are offline. Posters grow slightly as you move focus between them. Browse poster libraries to explore seasons, episodes, cast and related titles. Cached rows stay visible when your server is asleep; tvlauncher doesn’t wake it.
- **Choose a library language per profile.** [Use a linked Seerr account](docs/guide.md#library-language) to show translated titles and summaries in your libraries without changing server metadata, audio or subtitles.
- **Discover something new.** [Connect Seerr and optionally Watcharr](docs/guide.md#discover) to browse missing titles, request films or seasons, and get suggestions from your watched history and ratings. Discover does not save outside-library artwork or metadata to disk; library Search still works offline.
- **Play films and episodes in the launcher.** Get chapters, seek thumbnails, subtitle and audio controls, and skip or next-episode prompts when the server provides the relevant metadata. The built-in player remembers your subtitle choices per title and profile and plays locally stored movie and season trailers and season recaps. [YouTube recap search](docs/guide.md#season-recaps) uses the TV’s YouTube app and can be turned off per adult profile. You can also open titles in an external app, such as Native Jelly or PlxNative.
- **Send surround audio to your receiver.** The player supports AAC, Dolby Digital (AC-3) and Dolby Digital Plus (E-AC-3, including Atmos). Optional [passthrough](#dts-truehd-and-earc) sends DTS, DTS-HD Master Audio, DTS:X and Dolby TrueHD (including Atmos) to a compatible receiver. DTS:X, TrueHD and high-bitrate DTS-HD MA require the optional high-bitrate eARC module.
- **Watch live TV from your own source.** Bring an M3U playlist or Xtream Codes login and an XMLTV guide. Browse what’s on now and next, favourite channels and watch in the built-in player. No channels are bundled.
- **Give each viewer a profile.** Managers, Adults and Kids can have separate media sign-ins, tabs and playback preferences, with illustrated avatars and optional PINs. Managers can choose which apps Kids see.
- **Keep shared settings separate.** Use **This TV** to manage startup, receiver setup, live sources, opt-in unofficial YouTube recommendations and optional blocking of LG ads and telemetry. **Diagnostics** shows the TV model, firmware, launcher version and last completed library refreshes.

## Install on your TV

You need a **rooted LG TV with the Homebrew Channel** and **root SSH access with a key**. This replaces the Home screen; it’s not a store app. The guide describes the `main` branch. Check the [release notes](CHANGELOG.md) for what’s in your download.

1. Download `tvlauncher-<version>-webos-arm.tar.gz` from [Releases](https://github.com/Mokto/tvlauncher/releases) and unpack it.
2. From the unpacked directory, run `./install.sh root@<tv-ip> on`. It copies the files to `/media/developer/tvlauncher` and activates tvlauncher as Home for this boot. No toolchain needed.
3. Press Home on your remote. To configure media, press Up from the first row and navigate to the cog. Start at boot and LG privacy switches are off by default.

**To go back:** run `ssh root@<tv-ip> sh /media/developer/tvlauncher/takeover.sh off`, or reboot if **Start as Home** is off. Three crashes in a minute also restore the previous Home; a hang needs a manual rollback or reboot.

**To keep it after reboot:** enable **Settings → This TV → Startup → Start as Home**. Turn that off before rolling back permanently, or run `ssh root@<tv-ip> sh /media/developer/tvlauncher/takeover.sh boot off` before `takeover.sh off`. To update, run the installer from the new release.

## Screenshots

### Movie library

Browse posters while the focused film’s backdrop and synopsis stay in view.

![Movies tab with Arrival selected above a grid of films](docs/movies.png)

### Built-in player

Scrub with a preview thumbnail or open subtitles, audio, chapters and playback options from the same bar. Show a second text subtitle track at the top for a translation. This simulator capture uses generated artwork in place of video.

![The Martian player controls with a seek thumbnail, timeline and audio and subtitle buttons](docs/player.png)

### Profiles

Choose who’s watching to load their media accounts, tabs and playback preferences.

![Who’s watching screen with three illustrated profile avatars](docs/profiles.png)

### Settings

Managers can edit or delete other profiles without switching viewers. Open **This TV** for settings shared by everyone.

![Settings with separate Profiles and This TV sections, showing the shared device settings](docs/settings.png)

<details>
<summary>More screenshots: Shows, movie details and Live TV</summary>

![Shows tab with Severance selected alongside Andor, Breaking Bad, Chernobyl, Planet Earth II and The Bear](docs/shows.png)

![Movie detail page for The Martian with a 4K label and a Resume button](docs/title.png)

![Live TV guide with channel logos, favourite markers and programme times](docs/live-tv.png)

</details>

## Set up your media

- **Jellyfin and Plex:** Go to **Settings → Profiles → [profile] → Media accounts**. Authorize Jellyfin via Quick Connect or Plex via `plex.tv/link`. More on [Jellyfin](docs/guide.md#jellyfin), [Plex](docs/guide.md#plex) and [library tabs](docs/guide.md#library-tabs).
- **Live TV:** Go to **Settings → This TV → Shared media → Channels** and add your source. Add an XMLTV address under **Guide** if your source doesn’t supply one. See [supported streams and guide setup](docs/guide.md#live-tv).
- **Kids:** Use a restricted media-server account as well as the launcher’s allowed-app list. A profile PIN protects the launcher’s profile picker, not webOS or what an approved external app can show. See [profile controls and limits](docs/guide.md#profiles).

## Playing films

While a movie or episode loads, the player dims the cached backdrop without blurring it so the title and progress bar stay readable.

The built-in player uses LG’s hardware decoder when the TV supports the stream. It can fall back to a server transcode rather than re-encoding the video on the TV. Direct Play supports compatible H.264, H.265, AV1 and VP9 streams, with HDR10 and supported Dolby Vision profiles. Subtitles include plain text, styled ASS/SSA and image-based tracks such as PGS on Direct Play. The player streams as it goes, including when resuming or seeking, without waiting for the whole file. If it runs low on data, it pauses to refill the buffer and resumes automatically. Longer stalls show a slow-stream warning. The film player runs in a separate process so a player crash doesn’t take down Home. The playback controls show the local time in the top-right corner. The player’s **Info** panel explains why the server is converting a title. See the [playback guide](docs/guide.md#playing-films) for format limits and controls.

### DTS, TrueHD and eARC

The optional receiver path is **passthrough, not decoding**: it swaps the audio bursts produced by LG’s pipeline while LG keeps the playback clock. It supports DTS and DTS-HD MA; **TrueHD (including Atmos), DTS:X and high-bitrate DTS-HD MA** need the optional high-bitrate eARC kernel module. Without the module, TrueHD falls back to AC-3 and DTS tracks can fall back to a lower-rate stream or the DTS core.

On a TV whose own decoder takes DTS (the TV names DTS in its `tv.model.edidType` setting), DTS, DTS-HD MA and DTS:X tracks go to LG’s player as they are, without this setting: LG decodes them, or passes them to a receiver when Digital Sound Output is Pass Through. The swap is then used for TrueHD only.

Enable **Profiles → [profile] → Playback → Lossless audio to a receiver** and set LG’s **Digital Sound Output** to **Pass Through**. The module is separate, under **This TV → Receiver setup**. It checks the running kernel before loading.

- **LG C1, 03.53.45:** The author verified tvlauncher’s passthrough on a receiver. [Native Jelly PR #46](https://github.com/sostk/native-jelly/pull/46) documents the original implementation and receiver tests.
- **LG C1, 03.51.16:** A [community test](https://www.reddit.com/r/webos/comments/1y7k7d1/comment/19tbs6wy5drtx/?context=3) played a DTS:X demo from Jellyfin in tvlauncher’s built-in player. The Samsung HW-Q950A displayed DTS:X. TrueHD Atmos was not reported on this firmware.

## Build and contribute

See the [build and simulator guide](docs/guide.md#build-try-and-undo), [screenshot recipe](docs/guide.md#render-the-readme-screenshots), [compatibility and hardware checklist](docs/compatibility.md), and [changelog](CHANGELOG.md). If you test on hardware, include the TV model and firmware; for eARC, include what your receiver reports as the input format.

[GPL-3.0-or-later](LICENSE) · [Third-party notices](THIRD-PARTY-NOTICES.md)
