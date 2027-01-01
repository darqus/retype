<div align="center">
  <img src="packaging/linux/retype.svg" width="128" height="128" alt="Retype icon">

  # Retype

  **Исправляет слова, набранные в неправильной раскладке клавиатуры — автоматически.**

  Быстрый и приватный переключатель раскладки для Linux, Windows и macOS,
  вдохновлённый Punto Switcher. Определяет неверную раскладку, переписывает слово
  в нужном языке и переключает клавиатуру за вас.

  [![CI](https://github.com/darqus/retype/actions/workflows/ci.yml/badge.svg)](https://github.com/darqus/retype/actions/workflows/ci.yml)
  [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
  [![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](Cargo.toml)
  ![Platforms](https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows%20%C2%B7%20macOS-2d2d30)

  [![English](https://img.shields.io/badge/Language-English-blue.svg)](README.md)
  [![Русский](https://img.shields.io/badge/Язык-Русский-red.svg)](README.ru.md)

  [Возможности](#возможности) · [Платформы](#платформы) · [Команды](#повседневные-команды) · [Правила](#правила-преобразования) · [Документация](#документация)

</div>

---

Набрал несколько слов не в той раскладке? Retype замечает бессмысленный текст,
переписывает его на нужном языке и переключает клавиатуру — не ломая ваш поток ввода.

## Возможности

- **Автоматическое переключение и исправление раскладки:** словарная и n-граммная
  оценка для RU/EN (с заделом под другие языки); переписывает последнее слово на
  границе слова и переключает раскладку ОС. Ведущие символы терминальных команд
  тоже следуют раскладке (`.ьщв` → `/mod`), а завершающая пунктуация остаётся
  прозой.
- **Ручное управление и отмена:** преобразовать последнее слово или выделение,
  отменить последнее переключение или поставить авто-переключение на паузу с
  горячей клавиши или из меню в трее.
- **Исправление опечаток и Caps Lock:** консервативное исправление двойной
  заглавной (`WOrd` → `Word`) и Caps Lock (`hELLO` → `Hello`), а также
  кросс-раскладочные сниппеты с маркером позиции курсора `|`.
- **Память по приложениям и исключения:** восстановление последней раскладки для
  каждого приложения и исключение приложений по исполняемому файлу, заголовку
  окна или папке.
- **Интеграция с рабочим столом:** индикатор в трее/меню-баре, единое окно
  настроек (`retype --settings`) для Linux, Windows и macOS, настраиваемые
  горячие клавиши, звуковая обратная связь и автозапуск.
- **Текстовые инструменты:** транслитерация, инверсия регистра, вставка без
  форматирования (`Ctrl+Alt+V`), преобразование раскладки в буфере обмена,
  история буфера обмена и дневник — обе функции по явному включению.
- **Приватность прежде всего:** по умолчанию нет сети, нет телеметрии, в логи не
  пишется набранный текст. История буфера обмена и дневник выключены, пока вы их
  не включите.

## Платформы

Выберите вашу операционную систему ниже. Артефакты релизов, инструкции по сборке
и особенности платформы находятся во вкладке соответствующей системы.

<details open>
<summary><b>🐧 Linux</b> — X11 и Wayland</summary>

### Статус

| Платформа | Бэкенд | Статус |
| --- | --- | --- |
| **Linux / X11** | Нативный X11-бэкенд | ✅ Работает: захват → определение → безопасная замена → подавление инжектированных событий, исключения, горячие клавиши, трей, плавающий индикатор, автозапуск, настройки и защита защищённого ввода в меру возможностей ОС |
| **Linux / Wayland** | Opt-in бэкенд `evdev`/`uinput`; откат на X11/XWayland и порталы | ✅ Проверено в рантайме на GNOME: замена в режиме наблюдения, ограниченный по времени захват клавиатур с упорядоченным воспроизведением, вставка или переключение раскладки, определение терминалов и опциональный мост GNOME Shell для точной раскладки и идентификации окна |

### Установка из релиза

Скачайте `retype_<version>_amd64.deb` со страницы
[GitHub Releases](https://github.com/darqus/retype/releases/latest) и установите
пакет через менеджер пакетов, например:

```sh
sudo apt install ./retype_<version>_amd64.deb
```

### Сборка и установка из исходников

Требуется Rust **1.89+**. Сборка и установка для текущего пользователя (бинарник в
`~/.local/bin/retype`, ярлык приложения, иконка, man-страница и systemd-юнит
пользователя, который устанавливается, но не включается автоматически):

```sh
git clone https://github.com/darqus/retype.git
cd retype
packaging/linux/install.sh
```

Чтобы вместо этого собрать Debian-пакет, запустите `packaging/linux/build-deb.sh`
(или используйте готовый бинарник:
`RETYPE_BINARY=target/release/retype packaging/linux/build-deb.sh`).

### Запуск и диагностика

```sh
retype --diagnose          # сессия, раскладки, конфиг и возможности бэкенда
retype                     # запустить агент рабочего стола
retype --settings          # открыть окно настроек
retype --autostart-enable  # запускать Retype при входе (опционально)
```

### Доступ к вводу в Wayland

Для автоматического переключения в нативных Wayland-приложениях явно выдайте
доступ к вводу. Это устанавливает udev-правило с доступом на уровне кейлоггера для
пользователя текущей сессии, поэтому сначала изучите его:

```sh
retype input-access request
# посмотреть или отозвать позже:
retype input-access status
retype input-access revoke
```

### Особенности Linux и Wayland

- В нативной X11-сессии доступен полный бэкенд, включая плавающий индикатор.
- `retype` выбирает привилегированный бэкенд `evdev`/`uinput` в Wayland, если
  доступ к вводу выдан; иначе он откатывается на X11/XWayland (или порталы
  `GlobalShortcuts` в `retype wayland`). Принудительно выбрать режим можно через
  `retype x11` или `retype wayland`.
- Замены захватывают клавиатуры только на ограниченную транзакцию (watchdog 1.5 с);
  Retype никогда не владеет путём ввода всю свою жизнь.
- По умолчанию AT-SPI-слушатели и запросы текста полей не запускаются. Проверку
  полей через AT-SPI можно включить явно переменной `RETYPE_FIELD_TEXT=1`.
- Опциональное расширение GNOME Shell в
  `packaging/gnome-shell/retype-layout@retype` передаёт демону точную раскладку
  каждого окна и идентичность активного окна.
- Для демона под супервизором предназначен `packaging/linux/retype.service` —
  пользовательский systemd-юнит (устанавливается, но никогда не включается
  автоматически). Чтобы использовать его, выполните
  `systemctl --user enable --now retype.service`.
- Во время разработки `scripts/dev-sync.sh` пересобирает, устанавливает и
  перезапускает демон (автоматически переиспользуя активный systemd-юнит) и
  проверяет хеш работающего бинарника. Он никогда сам не включает `RETYPE_DEBUG`.
- Опциональная переменная
  `RETYPE_EVDEV_DEVICES=/dev/input/event3,/dev/input/event5` ограничивает захват
  (и hotplug) в Wayland конкретными устройствами.

### Ограничения

- Wayland по своей архитектуре ограничивает глобальный перехват клавиш. Без прав
  доступа к вводу Retype может назначать горячие клавиши через портал
  `GlobalShortcuts` и работать с XWayland-клиентами, но не может автоматически
  переключать нативные Wayland-приложения.
- 24-часовой прогон X11 под управлением `xdotool` остался стабильным по памяти, но
  потерял 6 из 334 365 набранных пробелов; 300-секундный прогон с физическим
  вводом прошёл чисто. Закрытие этого редкого окна гонки отслеживается в
  [`openspec/changes/punto-parity/tasks.md`](openspec/changes/punto-parity/tasks.md).

</details>

<details>
<summary><b>🪟 Windows</b> — Windows 10/11</summary>

### Статус

| Платформа | Бэкенд | Статус |
| --- | --- | --- |
| **Windows 10/11** | Низкоуровневый хук клавиатуры, управление раскладкой, Unicode-инъекция, общий агент | 🟡 Проверено в рантайме на реальном рабочем столе Windows: CLI, конфиг/правила/сниппеты, реестр автозапуска, перечисление и переключение раскладок, Unicode-инъекция/Backspace/каретка, полная замена `ghbdtn` → `привет` в Win32 `EDIT`, полный E2E агента в обе стороны (`руддщ ` → `hello ` и `hf,jnftn ` → `работает `) через реальный low-level хук с тестово помеченным синтетическим вводом, история буфера обмена и дневник, окна настроек/истории/дневника/поиска, фирменная иконка трея и меню с живым состоянием авто-переключения, команды трея, горячие клавиши `RegisterHotKey`, живые `reload`/`restart`/`layout`, перезапуск с повышением прав с сохранением `--config` и защита от второго экземпляра. Автоматическое переключение с физической клавиатуры через low-level хук всё ещё ждёт ручной матрицы проверок на железе |

### Установка из релиза

Скачайте `retype-<version>-setup.exe` со страницы
[GitHub Releases](https://github.com/darqus/retype/releases/latest) и запустите
установщик Inno Setup. Установщик не подписан; подпись через `signtool` — отдельный
этап релиза, для которого нужен сертификат.

### Сборка из исходников

```powershell
cargo build --release -p retype-app-windows
# Бинарник: target\release\retype-win.exe
```

Скрипт Inno Setup находится в `packaging/windows/retype.iss`:

```powershell
iscc /DAppVersion=<version> packaging\windows\retype.iss
```

Бинарник поддерживает `run`, `--diagnose`, `--config <path>`, текстовые
инструменты, `config`, `rules`, `snippets`, `clipboard`, `history`, `diary`,
`sound`, `search`, `verify`, `layouts`, `suggestions`, `words`, `update`, `data`,
`--settings`, `reload`, `restart`, `layout`, автозапуск, а также агент с треем и
горячими клавишами. Настройки, сохранённые в общем окне, можно перезагрузить в
работающий агент (включая изменения детектора и горячих клавиш); перезапуск
агента также доступен из окна настроек.

Оболочка Windows проверяется тестами под Windows, проверками в Wine и игнорируемым
нативным тестом рабочего стола:

```powershell
cargo test -p retype-windows --test windows_runtime -- --ignored --test-threads=1
```

### Ограничения

- Автоматическое переключение с физической клавиатуры всё ещё требует ручной
  матрицы проверок из [`docs/TESTING.md`](docs/TESTING.md).
- Установщик не подписан, а подписанные пакеты остаются отдельным этапом релиза.

</details>

<details>
<summary><b>🍎 macOS</b> — macOS 12+</summary>

### Статус

| Платформа | Бэкенд | Статус |
| --- | --- | --- |
| **macOS 12+** | CGEventTap, TIS, CGEvent-инъекция, AX-контекст | 🟡 Кросс-сборка под `aarch64-apple-darwin`; использует проверенное Rust-ядро и поддерживает настроенные пары/словари, окно настроек, историю буфера обмена/дневник, звуки, горячие клавиши, инструменты работы с выделением, действия меню и тот же набор CLI-команд, что и Windows. Пока не проверено в рантайме на реальном железе macOS |

### Установка из релиза

Скачайте macOS DMG или zip со страницы
[GitHub Releases](https://github.com/darqus/retype/releases/latest). Новые
релизы публикуют `Retype-<version>-macos-universal.zip` и
`Retype-<version>-macos-universal.dmg` (Apple Silicon + Intel), а также
`update-macos-aarch64.txt` и `update-macos-x86_64.txt`. В старом релизе `v0.1.3`
есть только arm64-архив `Retype-0.1.3.zip`.

Откройте DMG и перетащите `Retype.app` в Applications либо распакуйте архив и
выполните:

```sh
./packaging/macos/install.sh /path/to/Retype.app
```

При первом запуске выдайте разрешения **Accessibility**, **Input Monitoring** и
отправку событий в System Settings → Privacy & Security. Приложение запрашивает
их при старте, `retype-mac --diagnose` показывает их состояние, а страница
Troubleshooting в настройках выводит статус разрешений macOS. Релизные сборки
подписываются Developer ID и нотаризуются, если настроены секреты `MACOS_*`; без
них сборка подписывается ad-hoc, и macOS может попросить подтвердить первый запуск.

### Сборка из исходников

```sh
./packaging/macos/make-app.sh
# Создаёт dist/Retype.app (агент в меню-баре; universal arm64+x86_64, если
# установлены оба Rust-таргета, или задайте RETYPE_UNIVERSAL=1)
```

`RETYPE_UNIVERSAL=1` собирает и `aarch64-apple-darwin`, и `x86_64-apple-darwin`,
объединяя их через `lipo`. `RETYPE_CODESIGN_IDENTITY` задаёт сертификат
Developer ID; без него приложение подписывается ad-hoc.
`packaging/macos/package-dmg.sh` создаёт universal DMG и zip, а
`packaging/macos/notarize.sh` отправляет приложение или DMG в Apple notary
service и закрепляет тикет.

### Удаление

```sh
./packaging/macos/uninstall.sh --purge-data
```

Скрипт завершает Retype, удаляет LaunchAgent `com.retype.agent`, удаляет
`Retype.app`, а с `--purge-data` также настройки, историю буфера обмена, дневник
и кэши. Без `--purge-data` пользовательские данные сохраняются. Флаг `--keep-app`
удаляет только LaunchAgent и состояние агента.

### CLI и тесты

Бинарник поддерживает `run`, `--diagnose`, `--config <path>`, текстовые
инструменты, `config`, `rules`, `snippets`, `clipboard`, `history`, `diary`,
`sound`, `search`, `verify`, `layouts`, `suggestions`, `words`, `update`, `data`,
`--settings`, `reload`, `restart`, `quit`, `layout`, автозапуск, а также агент в
меню-баре с горячими клавишами.

Оболочка macOS проходит кросс-сборку и строгий Clippy, а её чистые таблицы клавиш
и раскладок тестируются на Linux:

```sh
cargo test -p retype-core -p retype-agent -p retype-config -p retype-desktop -p retype-startup -p retype-update -p retype-macos -p retype-sound -p retype-app-macos
```

### Ограничения

- Ещё не проверено в рантайме на реальном железе macOS.
- Подпись/нотаризация требуют секретов Apple Developer; без них сборка подписана
  ad-hoc.
- `v0.1.3` опубликован как arm64-only ad-hoc zip; для Intel Mac нужен universal
  build из более нового релиза.

</details>

**Честные ограничения:**

- Windows проверен на реальном рабочем столе Windows (включая общие окна UI и
  исполнитель замен на реальном контроле Edit), но автоматическое переключение с
  физической клавиатуры через low-level хук всё ещё требует ручной матрицы из
  [`docs/TESTING.md`](docs/TESTING.md), а подписанные пакеты остаются отдельным
  этапом релиза. macOS всё ещё требует проверки в рантайме на реальном железе. Все
  три платформы используют общее ядро переключения, горячие клавиши, инструменты
  выделения, действия трея/меню, автозапуск, обновления, звуки, CLI и egui-окна
  настроек/истории/дневника (`retype-desktop`); плавающий индикатор раскладки
  остаётся только в X11.
- 24-часовой прогон X11 под управлением `xdotool` остался стабильным по памяти, но
  потерял 6 из 334 365 набранных пробелов; 300-секундный прогон с физическим
  вводом прошёл чисто. Закрытие этого редкого окна гонки отслеживается в
  [`openspec/changes/punto-parity/tasks.md`](openspec/changes/punto-parity/tasks.md).
- Wayland по своей архитектуре ограничивает глобальный перехват клавиш. Без прав
  доступа к вводу Retype может назначать горячие клавиши через портал
  `GlobalShortcuts` и работать с XWayland-клиентами, но не может автоматически
  переключать нативные Wayland-приложения.

## Повседневные команды

Полный список команд: `retype --help`.

```sh
retype --settings [section]          # окно настроек (General, Hotkeys, Snippets, ...)
retype --diagnose                    # диагностика сессии, раскладок и доступа к вводу
retype case "hELLO"                  # инвертировать регистр -> "Hello"
retype snippets list                 # список настроенных текстовых сокращений
retype snippets add "brb => be right back|"
retype rules list                    # показать правила преобразования
retype config export settings.conf   # переносимый бэкап настроек
```

## Обновления

Проверка обновлений по умолчанию **выключена** (`update-check = false`): сетевой
запрос не выполняется ни при запуске, ни из трея/меню-бара, ни из
Settings → Updates, ни через `retype update check` / `retype update download`. При
выключенной проверке команда подсказывает, как её включить.

Если проверка включена (`retype config set update-check true`), Retype проверяет
подписанный manifest один раз при запуске и по явному запросу — фонового таймера
нет. На всех трёх платформах manifest представляет собой текстовый файл с
Ed25519-подписью:

```text
version = 0.2.0
url = https://github.com/darqus/retype/releases/latest/download/retype_0.2.0_amd64.deb
sha256 = <hex SHA-256 of the package>
signature = <hex Ed25519 signature of the lines above>
```

URL manifest по умолчанию:
`https://github.com/darqus/retype/releases/latest/download/update-<os>-<arch>.txt`
(например, `update-linux-x86_64.txt`). Настройка `update-url` заменяет его на
другой URL или локальный путь. Ключ проверки: `update-key`, если задан, иначе
`RETYPE_UPDATE_KEY` времени сборки, иначе встроенный ключ проекта.

```sh
retype update check                # проверить подписанный manifest (сеть по запросу)
retype update download [dir]       # скачать + проверить SHA-256, ничего не устанавливать
retype update verify <manifest> <file>   # проверить подпись manifest и хеш файла
retype update keygen <key-file>    # создать ключ подписи Ed25519 (0600 на Unix)
retype update sign <manifest> <key-file>
```

Скачивание происходит только после явного клика или команды: **Download and verify**
в Settings → Updates, **Download update** в трее Linux, **Check for updates** в
трее Windows / меню-баре macOS (с вопросом перед скачиванием) или
`retype update download`. Пакет загружается в папку `updates/` каталога данных
через временные файлы `.part`, сверяется с `sha256` из manifest и только потом
получает итоговое имя; Retype никогда не запускает и не устанавливает его. Откройте
показанную папку (Linux `xdg-open`, Windows Explorer `/select`, macOS Finder `-R`)
и установите пакет вручную через пакетный менеджер или установщик ОС.

Сетевой доступ использует системный `curl` (`curl.exe` в Windows) с таймаутами
соединения/общего времени, ограничением протоколов `http`/`https` и лимитами
размера. Подпись manifest проверяется до того, как будет предложено скачивание.

## Правила преобразования

Правила хранятся в `config.conf` и применяются раньше определения раскладки:

```ini
rule = API => deny, exact, sensitive, priority=10
rule = env => convert, prefix, insensitive
rule = Password: => deny, contains
```

- **Режимы сопоставления:** `exact`, `prefix`, `contains`.
- **Действия:** `convert` (всегда переключать), `deny` (никогда не переключать).
- **Регистр и приоритет:** `sensitive` или `insensitive`, опционально `priority=N`.

Настройка `no-switch = token` остаётся обратно совместимым точным регистронезависимым
правилом запрета. Правила также можно редактировать в окне настроек или через
`retype rules add|remove|enable|disable`.

## Сборка и тестирование

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run --release -p retype-core --example bench
```

Измерено на Linux x86_64 (release, 12-ядерная машина разработчика): преобразование
раскладки ~0.33 мкс/операция, определение ~1.1 мкс/операция, полный токен движка
(7 символов) ~43 мкс. Бюджет хука — 5 мс p99. Значения зависят от частоты CPU и
нагрузки; перед сравнением перезапустите бенчмарк.

<details>
<summary><strong>Cargo Scripts (панель VS Code и CLI)</strong></summary>

Воркспейс экспортирует скрипты в `[workspace.metadata.scripts]` для панели
**Cargo Scripts** в VS Code:

- `build`, `check`, `test`, `fmt`, `fmt-check`, `lint`, `lint-strict`
- `run`, `run-x11`, `settings`, `diagnose`
- `ui`, `ui-manual`, `sandbox`, `live-x11`
- `stress`, `soak`, `e2e-matrix`, `focus-e2e`, `wayland-e2e`, `snippet-e2e`
- `lock-check`, `atspi-check`, `portal-check`

Запускать из терминала через `cargo run-script <name>` после однократной установки
раннера:

```sh
cargo install cargo-run-script
```

</details>

## Документация

Технические документы в каталоге `docs/` пока доступны на английском языке.
Проект использует [OpenSpec](https://openspec.dev/docs): с установленным CLI
можно запустить `openspec validate add-retype-mvp` или
`openspec show add-retype-mvp`.

| Документ | Что описывает |
| --- | --- |
| [`docs/FEATURE_MATRIX.md`](docs/FEATURE_MATRIX.md) | Возможности Punto Switcher и текущая реализация |
| [`docs/PACKAGING.md`](docs/PACKAGING.md) | Пакеты, скрипты установки и метаданные ОС |
| [`docs/TESTING.md`](docs/TESTING.md) | Автоматическая и ручная матрица тестов для Windows/macOS и Linux |
| [`docs/THREAT_MODEL.md`](docs/THREAT_MODEL.md) | Допущения безопасности, защищаемые пути и остаточные риски |
| [`docs/SPEC_STATUS.md`](docs/SPEC_STATUS.md) | Построчный статус каждого отслеживаемого требования |
| [`openspec/project.md`](openspec/project.md) | Контекст продукта, цели и не-цели |
| [`openspec/changes/add-retype-mvp/specs/core/spec.md`](openspec/changes/add-retype-mvp/specs/core/spec.md) | Контракт поведения MVP |

Английская версия: [`README.md`](README.md).

## Принципы

- **Быстро:** ограниченная работа в хуке клавиатуры; никаких обращений к диску или
  UI на горячем пути.
- **Безопасно:** никогда не трогать защищённый ввод; проверять перед удалением
  текста; всегда должна быть возможность отмены.
- **Приватно:** по умолчанию нет сети, нет телеметрии, набранный текст не попадает
  в логи.
- **Кроссплатформенно:** одно чистое Rust-ядро и тонкие бэкенды ОС.
- **Честно:** на платформах вроде Wayland неподдерживаемые возможности
  сообщаются явно, а не тихо не работают.

## Структура воркспейса

```text
crates/
├── retype-core         # чистая логика без зависимостей от ОС
├── retype-agent        # общие решения: Agent, замена, исключения
├── retype-config       # общие настройки и пути конфигурации платформ
├── retype-startup      # общий автозапуск (desktop file, LaunchAgent, реестр)
├── retype-update       # общие проверка/скачивание подписанных обновлений и диалоги
├── retype-sound        # общие звуки обратной связи (Linux players / Windows PlaySound / macOS afplay)
├── retype-desktop      # общие egui-настройки, хранение и просмотр истории/дневника
├── retype-platform     # трейты платформы и общие типы
├── retype-linux        # X11-бэкенд, определение Wayland
├── retype-wayland      # привилегированный evdev/uinput бэкенд, GlobalShortcuts
├── retype-windows      # Windows-бэкенд (хук, раскладка, инъекция)
├── retype-macos        # macOS-бэкенд (event tap, TIS, CGEvent, AX)
├── retype-app          # Linux-агент рабочего стола, трей, настройки
├── retype-app-windows  # тонкая оболочка Windows-агента
├── retype-app-macos    # тонкая оболочка macOS-агента
└── retype-testbed      # стенд разработчика для пути ввода
```

Цикл принятия решений общий: Linux-демон и оболочки Windows/macOS используют
`retype_agent::Agent`. Словари, выученные слова и воспроизведение звуков тоже
общие (`retype-config` и `retype-sound`), а платформенные крейты предоставляют
только примитивы ОС.

## Лицензия

Retype распространяется по [MIT License](LICENSE).
