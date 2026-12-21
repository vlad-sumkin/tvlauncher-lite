# Changelog

## [0.9.0](https://github.com/vlad-sumkin/tvlauncher-lite/compare/v0.8.0...v0.9.0) (2026-12-21)


### Features

* TVLauncher Lite (Jellyfin, YouTube, Lampa Favorites) + deep-link and aspect fixes ([21f28eb](https://github.com/vlad-sumkin/tvlauncher-lite/commit/21f28ebb25eb8a6d37eece25811dedd09ecb8b99))


### Bug Fixes

* **ipk:** satisfy shellcheck SC2115 on cleanup rm ([385495d](https://github.com/vlad-sumkin/tvlauncher-lite/commit/385495de3182a7bc170b692d57f6601867b0924a))
* resolve clippy lints and merge lampa tests ([c4cafec](https://github.com/vlad-sumkin/tvlauncher-lite/commit/c4cafecaf192f86d5d0e2b193b5d886cae1cb81a))

## [0.8.0](https://github.com/Mokto/tvlauncher/compare/v0.7.0...v0.8.0) (2026-12-14)


### Features

* **lossless:** log LG's renderer requests when the carrier gets no write ([#43](https://github.com/Mokto/tvlauncher/issues/43)) ([0e2ec3f](https://github.com/Mokto/tvlauncher/commit/0e2ec3fc4fddedbe0fae78a3c6d2e818186a0db7))
* **player:** faster hold seek and subtler chapter marks ([#49](https://github.com/Mokto/tvlauncher/issues/49)) ([17abde6](https://github.com/Mokto/tvlauncher/commit/17abde6455f79673e20b8b2812dc28aae60b5af5))
* **player:** send DTS as it is to a TV whose decoder takes it ([#47](https://github.com/Mokto/tvlauncher/issues/47)) ([a57451f](https://github.com/Mokto/tvlauncher/commit/a57451fcfd6d7239775b3dd19c35baab335725cd))


### Bug Fixes

* **player:** keep movie and episode backdrops sharp while loading ([#50](https://github.com/Mokto/tvlauncher/issues/50)) ([b471b9e](https://github.com/Mokto/tvlauncher/commit/b471b9e8e4d957b4823ebdd3823ec97c7615e6e6))

## [0.7.0](https://github.com/Mokto/tvlauncher/compare/v0.6.0...v0.7.0) (2026-12-03)


### Features

* play local trailers and season recaps in the launcher player ([#37](https://github.com/Mokto/tvlauncher/issues/37)) ([e07a7a8](https://github.com/Mokto/tvlauncher/commit/e07a7a88a16735f7e4ebba72f01a1eed931bf409))
* show local time in the film player controls ([#42](https://github.com/Mokto/tvlauncher/issues/42)) ([325d72c](https://github.com/Mokto/tvlauncher/commit/325d72ca3d49d3b9a68b5b19277fbe813a6b51c2))


### Bug Fixes

* pause and show Buffering when the film stream runs dry ([#38](https://github.com/Mokto/tvlauncher/issues/38)) ([6da2c35](https://github.com/Mokto/tvlauncher/commit/6da2c3509340a8847f649421047d0f736360638f))

## [0.6.0](https://github.com/Mokto/tvlauncher/compare/v0.5.0...v0.6.0) (2026-11-30)


### Features

* add Discover tab with Seerr recommendations, requests and optional Watcharr history ([#30](https://github.com/Mokto/tvlauncher/issues/30)) ([6356ac2](https://github.com/Mokto/tvlauncher/commit/6356ac2938acd28f4d03fb4b05783a664d356b17))
* add per-profile library metadata language ([#32](https://github.com/Mokto/tvlauncher/issues/32)) ([b920f0d](https://github.com/Mokto/tvlauncher/commit/b920f0d19d411d0d366c962b256a68ac8d990ed0))
* let managers delete profiles ([#34](https://github.com/Mokto/tvlauncher/issues/34)) ([a9cbfb3](https://github.com/Mokto/tvlauncher/commit/a9cbfb3650736142c7243b14bfc8a437ec8548be))
* snooze Continue watching cards ([#35](https://github.com/Mokto/tvlauncher/issues/35)) ([c5428c5](https://github.com/Mokto/tvlauncher/commit/c5428c524626185e6d87fe128ac15f576ae3b118))


### Bug Fixes

* keep the FFmpeg source tarball in the CI cache and fail release without it ([#29](https://github.com/Mokto/tvlauncher/issues/29)) ([ca37183](https://github.com/Mokto/tvlauncher/commit/ca37183d68c02031659844b34be21ca69dfc8079))
* open Continue watching on the title page and start resumed playback without stalling ([#31](https://github.com/Mokto/tvlauncher/issues/31)) ([8d04f28](https://github.com/Mokto/tvlauncher/commit/8d04f2875ce8415c82b50250d314e89d9d7d0066))
* remember subtitle choices per title and profile ([#33](https://github.com/Mokto/tvlauncher/issues/33)) ([0850461](https://github.com/Mokto/tvlauncher/commit/0850461f3f626c6394b00012e90574868d150bc8))
* turn the search bar into a plain heading and wrap result captions ([#27](https://github.com/Mokto/tvlauncher/issues/27)) ([a3e76c0](https://github.com/Mokto/tvlauncher/commit/a3e76c075e490abec963b436b774bf99f65ccd6e))

## [0.5.0](https://github.com/Mokto/tvlauncher/compare/v0.4.0...v0.5.0) (2026-11-28)


### Features

* add offline library search and playback diagnostics ([#21](https://github.com/Mokto/tvlauncher/issues/21)) ([f8bf368](https://github.com/Mokto/tvlauncher/commit/f8bf368aeb8e61f9d1f53afb36caacdc00556b0c))
* add optional second subtitle track and polish the film player ([#24](https://github.com/Mokto/tvlauncher/issues/24)) ([60c84be](https://github.com/Mokto/tvlauncher/commit/60c84be88afdaf66f4323810280e98db4114e18f))
* live poster search in the tab row with shared-ID deduplication ([#25](https://github.com/Mokto/tvlauncher/issues/25)) ([4db7cac](https://github.com/Mokto/tvlauncher/commit/4db7cac4b262987dece453e57b2997b8112052c5))

## [0.4.0](https://github.com/Mokto/tvlauncher/compare/v0.3.0...v0.4.0) (2026-11-27)


### Features

* configurable Home tab and redesigned profile picker with 38 avatars ([#13](https://github.com/Mokto/tvlauncher/issues/13)) ([4373e04](https://github.com/Mokto/tvlauncher/commit/4373e04f4da9857f9c1c5054a7a6f78f8481fb22))
* redesign film player controls, layered Back and accelerating seek taps ([#18](https://github.com/Mokto/tvlauncher/issues/18)) ([ee10783](https://github.com/Mokto/tvlauncher/commit/ee10783ba1021c12e544e40c97bf2a03282ec116))
* redesign Settings with separate Profiles and This TV areas ([#15](https://github.com/Mokto/tvlauncher/issues/15)) ([be236ce](https://github.com/Mokto/tvlauncher/commit/be236ce01cb0370024bec5af9935068153baa2f1))


### Bug Fixes

* show episode on Continue watching cards and let them be removed ([#16](https://github.com/Mokto/tvlauncher/issues/16)) ([aefff65](https://github.com/Mokto/tvlauncher/commit/aefff65de75d6a622573ca2c93129cd0f12328e3))

## [0.3.0](https://github.com/Mokto/tvlauncher/compare/v0.2.0...v0.3.0) (2026-11-26)


### Features

* a smaller picture cache, shared between Jellyfin and Plex ([#11](https://github.com/Mokto/tvlauncher/issues/11)) ([60bd25a](https://github.com/Mokto/tvlauncher/commit/60bd25a66c0669ac908899f4c36f8a8963b09e72))
* add a built-in film player for Jellyfin and Plex titles ([#8](https://github.com/Mokto/tvlauncher/issues/8)) ([585c529](https://github.com/Mokto/tvlauncher/commit/585c529182a7da4eb3b9873a7dded143a1973a91))
* faster cold boot and first Home paint ([#6](https://github.com/Mokto/tvlauncher/issues/6)) ([fad53f4](https://github.com/Mokto/tvlauncher/commit/fad53f4bf617a07dbac6ceaa5dd797797426bd5f))
* Jellyfin and Plex library tabs ([#7](https://github.com/Mokto/tvlauncher/issues/7)) ([f20251a](https://github.com/Mokto/tvlauncher/commit/f20251a1a59626d7ca47531849822b94394e5d28))
* live TV tab with a programme guide, HLS, M3U and Xtream sources ([08af576](https://github.com/Mokto/tvlauncher/commit/08af576247a781c17adf485645754591a3a18c1e))
* local profiles with Manager, Adult and Kid roles, avatars and optional PINs ([#12](https://github.com/Mokto/tvlauncher/issues/12)) ([8abf1cd](https://github.com/Mokto/tvlauncher/commit/8abf1cd43f735c50912e722d2b9203b73e6db6e2))
* play a live MPEG-TS stream through LG's media pipeline ([4528ab1](https://github.com/Mokto/tvlauncher/commit/4528ab106e84ca7cfcdf58bf421a5f32a4c21fd7))
* richer title pages, Home key fix, AV1/VP9 direct play and player polish ([#9](https://github.com/Mokto/tvlauncher/issues/9)) ([38797a9](https://github.com/Mokto/tvlauncher/commit/38797a9c3b5082c26c127c05b4881bbfee7e026b))
* start as Home earlier in a boot, and keep a background preload from covering the input ([#10](https://github.com/Mokto/tvlauncher/issues/10)) ([690bc16](https://github.com/Mokto/tvlauncher/commit/690bc167ad2a98006c0de49621713ea01e6b7d5a))

## [0.2.0](https://github.com/Mokto/tvlauncher/compare/v0.1.0...v0.2.0) (2026-11-24)


### Features

* Continue watching on Plex ([9751869](https://github.com/Mokto/tvlauncher/commit/9751869175172e2e61c4ac6efaa4ad68b28a6328))
