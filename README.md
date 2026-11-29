# Dism+++ — бесплатная очистка и настройка Windows

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/kabzon93region/DismCleaner)](https://github.com/kabzon93region/DismCleaner/releases/latest)
[![Windows 10 22H2 tested](https://img.shields.io/badge/Windows-10%2022H2%20tested-0078D6)](#ограничения)
[![Rust 1.100](https://img.shields.io/badge/Rust-1.100.0-f74c00)](#сборка-из-исходников)
[![egui 0.31](https://img.shields.io/badge/egui-0.31-4c6ef5)](#сборка-из-исходников)
[![x64](https://img.shields.io/badge/arch-x64-informational)](#ограничения)
[![Size 3.5 MB](https://img.shields.io/badge/size-3.5%20MB-success)](https://github.com/kabzon93region/DismCleaner/releases/latest)
[![Tests: 157 + 206](https://img.shields.io/badge/tests-157%20%2B%20206%20passed-brightgreen)](dism-cleaner/crates)
[![Languages: RU + EN](https://img.shields.io/badge/languages-RU%20%2B%20EN-blueviolet)](dism-cleaner/assets/locales)
[![Dependencies: 6 direct / 371 total](https://img.shields.io/badge/deps-6%20direct%20%7C%20371%20total-informational)](THIRD_PARTY_NOTICES.md)
[![CI](https://github.com/kabzon93region/DismCleaner/actions/workflows/build.yml/badge.svg)](https://github.com/kabzon93region/DismCleaner/actions/workflows/build.yml)
Одна программа вместо десятка утилит: очистка мусора, удаление ненужных программ и
приложений, управление компонентами и обновлениями, обратимые настройки Windows.
Бесплатно, с открытым кодом, без подписок, регистрации и рекламы.

Проверено на Windows 10 22H2 x64; сборки для Windows 11 проверяются.
![Окно Dism+++: очистка по правилам Dism++](docs/images/dismpp-main.png)
## Что умеет

| Вкладка | Что делает |
|---|---|
| Очистка | мусор по правилам Dism++ с оценкой объёма до удаления |
| Настройки | обратимые настройки Windows: включить, вернуть как было |
| Запуск | службы и автозагрузка: отключить и вернуть как было |
| Оптимизация | настройки из каталога Dism++, значения и откат |
| Appx | приложения Магазина: список, зависимости, удаление |
| Обновления | установленные обновления Windows |
| Компоненты | компоненты и дополнительные возможности системы |
| Программы | список установленных программ и удаление |
| Сведения | версия Windows, процессор, память, диски, режим запуска |

Язык интерфейса переключается в «Настройки программы» (шестерёнка в верхней строке) и
применяется после перезапуска. Сейчас есть русский и английский; все тексты программы,
журнал и консоль лежат в файлах `locales\ru.txt` и `locales\en.txt`, названия правил —
в `Config\Languages\ru.xml` и `en.xml`. Недостающая строка показывается по-русски,
поэтому файл языка можно пополнять без пересборки.

Есть пресеты: набор галочек можно сохранить в файл и применить на другом ПК, а набор
для всего ПК — выполнить одной кнопкой с предпросмотром каждого шага. В набор входят
и настройки Windows, а отмеченные приложения Appx удаляются при запуске (необратимо). Профиль второго проекта (Win-10-Tweaker) переносится в окне
через «Наборы ПК ▾ → Импорт профиля…» или командой
`dism-scan --import-tweaker "профиль.json" --out "набор.txt"` — незнакомые настройки
видны в отчёте и не угадываются.

## Быстрый старт

1. Скачайте папку программы из [раздела Releases](https://github.com/kabzon93region/DismCleaner/releases)
   (архив `DismCleaner-1.1.0-win-x64.zip`) и распакуйте в любую папку.
2. Запустите `Запуск.cmd` — он попросит права администратора, поставит программу в
   `C:\DismCleaner` и запустит её оттуда. Если нужна установка в `Program Files`,
   запустите `Установить в Program Files.cmd` из той же папки.
3. Удаляется программа как обычное приложение: «Параметры → Приложения» → Dism+++.
   Наборы и журналы пользователя лежат отдельно, в `%LOCALAPPDATA%\DismCleaner`, и
   при удалении не пропадают.

Выпуск пока без цифровой подписи, поэтому Windows может показать предупреждение при
первом запуске — это ожидаемо. Целостность проверяется по контрольным суммам:
`dism-installer.exe verify --dir .` в папке программы.

Запускать окно прямо из папки проекта или из профиля можно, но в этом режиме
программа только смотрит и оценивает: такую папку может изменить обычный
пользователь, поэтому менять систему из неё запрещено. Причина отказа видна командой
`dism-scan --where`.

Установщик — отдельная команда, если запускать из консоли:

```powershell
dism-installer.exe install --dir C:\DismCleaner
dism-installer.exe status
dism-installer.exe uninstall
```

## Сборка из исходников

Нужны Windows 10/11 x64, [Rust](https://rustup.rs) и Visual Studio Build Tools
(компонент «C++ Build Tools»). Проверено на Rust 1.100.0 и Windows 10 22H2 x64; Windows 11 пока не проверялась.

```powershell
cd dism-cleaner
powershell -NoProfile -ExecutionPolicy Bypass -File ..\tools\cargo.ps1 test --release --workspace
powershell -NoProfile -ExecutionPolicy Bypass -File ..\tools\cargo.ps1 build --release --workspace
```

Скрипт `tools\cargo.ps1` подставляет окружение Visual Studio и пишет журнал сборки в
`analysis\logs`. Готовые файлы появятся в `dism-cleaner\target\release`.

Собрать выпуск целиком (бинарники в папке программы, `SHA256SUMS.txt` и заметки о
выпуске): `tools\release.ps1`. Проверить целостность скачанных файлов:
`dism-installer.exe verify --dir .` — установщик сам сверяет файлы с контрольными
суммами до и после копирования.

## Тесты

`cargo test --release --workspace` — 206 тестов движка и 157 тестов окна, плюс пример
из документации. Тесты не меняют систему: работа с реестром, файлами и внешними
командами проверяется на подменённых ответах.

## Ограничения

- **Windows 10 22H2 x64 — проверенная система.** На Windows 11 программа работает по
  тем же правилам, но отдельного прогона не было: такие строки в
  [таблице совместимости](docs/tweaker-compatibility.md) помечены «перенесено», а не
  «проверено».
- **Выпуск пока без цифровой подписи.** Windows может показать предупреждение
  SmartScreen; целостность проверяется по `SHA256SUMS.txt`.
- **Применение настроек, служб и автозагрузки** проверено тестами на подменённых
  данных; отдельный живой прогон отложен.
- **Обслуживания и резервного копирования** (точки восстановления, драйверы) в
  первый выпуск нет.

## Лицензии

- Код программы — **MIT**, полный текст в [LICENSE](LICENSE). © 2026 kabzon93region.
- Правила и переводы Dism++ — MIT, проект Chuyu-Team/Dism-Multi-language; текст
  лицензии лежит рядом с данными (`dism-cleaner/assets/LICENSE-Dism-Multi-language.txt`).
- Библиотеки и шрифты — см. [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Публичный архив и репозиторий

Исходники и выпуски открыты: **https://github.com/kabzon93region/DismCleaner**.
Публикуется не весь рабочий каталог, а собранный по списку разрешённого: в рабочем
каталоге есть закрытые файлы и заметки разбора, которых в открытом доступе быть не
должно. Порядок сборки и проверки — [docs/36-public-export.md](docs/36-public-export.md).

## Авторы и благодарности

Программа стоит на чужом труде, и мы говорим об этом прямо. Спасибо всем, чьи
правила, переводы, библиотеки и шрифты здесь используются:

- **Dism++ и Dism-Multi-language** — авторы правил и скриптов очистки, настроек и переводов:
  проект [Chuyu-Team](https://github.com/Chuyu-Team/Dism-Multi-language), лицензия
  MIT. Оттуда взят каталог правил `Data.xml` и переводы; тексты правил не
  переписывались. Спасибо также всем, кто присылал правила и переводы в этот проект.
- **WinTweaker (Win-10-Tweaker)** — [kabzon93region](https://github.com/kabzon93region/Win-10-Tweaker):
  независимая реализация твикера, из её требований выросли вкладки «Настройки»,
  «Службы», «Автозагрузка» и «Сведения». Код оттуда не копировался.
- **egui и eframe** — [Emil Ernerfeldt и участники egui](https://github.com/emilk/egui),
  MIT/Apache-2.0: окно и элементы интерфейса.
- **roxmltree** — [Yevhenii Reizner](https://github.com/RazrFalcon/roxmltree),
  MIT/Apache-2.0: разбор каталога правил.
- **raw-window-handle** — участники
  [rust-windowing](https://github.com/rust-windowing/raw-window-handle),
  MIT/Apache-2.0: доступ к системному окну.
- **Шрифты** — Ubuntu (Canonical), Noto Emoji (Google), Hack (Source Foundry),
  emoji-icon-font; тексты лицензий в [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
- **Rust** — команда языка Rust и участники проекта, MIT/Apache-2.0: на нём
  написана программа.
- **Microsoft** — документация по Windows, DISM и Win32: по ней сверялось
  поведение, никакие чужие скрипты и исполняемые файлы не поставляются.

Если вы автор материала, который здесь не указан, напишите в issue — добавим и
поблагодарим. Полный список сторонних материалов с лицензиями —
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Поддержать проект

Программа бесплатная и без подписок: все функции доступны без регистрации, ключа и
интернета. Если она оказалась полезной, можно добровольно поддержать её развитие —
[страница поддержки](https://www.donationalerts.com/r/kabzon93region).

Ссылка есть и в самой программе: кнопка «Поддержать ♥» в верхней строке. Перед
запуском действия, которое меняет систему, показывается то же окно с картинкой и
ссылкой; кнопка «ОК» становится доступна через пять секунд, а закрытие окна просто
отменяет действие. Жертвовать ничего не нужно — программа работает одинаково.

