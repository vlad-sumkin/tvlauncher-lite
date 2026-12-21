# tvlauncher Lite

Лёгкий русскоязычный Android TV-лаунчер для root-телевизоров LG webOS (форк [Mokto/tvlauncher](https://github.com/Mokto/tvlauncher)).

## Возможности Lite-версии
- **Поддержка:** Jellyfin (`org.litefin.app` и другие клиенты), YouTube (`org.bolli.youtube`) и Lampa (`lampa.tv` через CUB API).
- **Фоны фильмов/сериалов:** плавная смена фоновых постеров на главном экране каждые 30 секунд.
- **Русский язык и RU/EN клавиатура**
- **Максимальная лёгкость**

## Автоустановка и обновления (Homebrew Channel)
Добавьте репозиторий в Homebrew Channel:
```
https://raw.githubusercontent.com/vlad-sumkin/tvlauncher/feed/repo.json
```

## Скрипт-мост для Lampa
Для открытия карточек из лаунчера напрямую в `lampa.tv` подключите плагин [lampa-bridge.js](https://github.com/vlad-sumkin/tvlauncher-lite/raw/refs/heads/main/docs/lampa-bridge.js) в приложении `Lampa`.

## Лицензия
GPL-3.0-or-later, см. [LICENSE](LICENSE).
