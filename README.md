# tvlauncher Lite

Лёгкий русскоязычный Android TV-лаунчер для root-телевизоров LG webOS (форк [Mokto/tvlauncher](https://github.com/Mokto/tvlauncher)).

## Возможности Lite-версии
- **Только нужные сервисы:** Jellyfin (`org.litefin.app` и другие клиенты), YouTube (`org.bolli.youtube`) и Lampa (`lampa.tv` через CUB API).
- **Вкладка «Избранное»:** только избранное из Lampa по категориям (`Закладки`, `Понравилось`, `Позже`, `Смотрю`, `Запланировано`, `Ожидает`, `Просмотрено`, `Брошено`), без истории просмотров.
- **Прямой запуск в приложениях:** встроенный плеер, FFmpeg, libass, eARC/HBR, Plex, IPTV, Seerr/Watcharr и профили полностью удалены.
- **Фоны фильмов/сериалов:** плавная смена фоновых постеров на главном экране каждые 30 секунд с корректным кадрированием (без растягивания).
- **Все настройки в одном месте:** авторизация Jellyfin, YouTube и Lampa вынесена прямо в раздел «Сервисы».
- **Русский язык и RU/EN клавиатура:** полная русификация интерфейса, поиск по библиотекам и избранному.
- **Максимальная лёгкость:** простой idle-цикл без лишней нагрузки на CPU, `lto = "fat"`, `codegen-units = 1`, `panic_immediate_abort`, `target-cpu=cortex-a53`.

## Автоустановка и обновления (Homebrew Channel)
Добавьте репозиторий в Homebrew Channel:
```
https://raw.githubusercontent.com/vlad-sumkin/tvlauncher/feed/repo.json
```

## Скрипт-мост для Lampa
Для открытия карточек из лаунчера напрямую в `lampa.tv` подключите [docs/lampa-bridge.js](docs/lampa-bridge.js) в `index.html` приложения `lampa.tv`.

## Лицензия
GPL-3.0-or-later, см. [LICENSE](LICENSE).
