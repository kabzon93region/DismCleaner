# Сторонние материалы и их лицензии

Программа Dism+++ распространяется по лицензии MIT — полный текст в файле
[LICENSE](LICENSE). Ниже перечислено всё, что в неё входит по частям: данные,
библиотеки и шрифты, а также лицензии их авторов.

## Правила и переводы Dism++

- Что: `dism-cleaner/assets/Data.xml`, `ru.xml`, `en.xml` — каталог правил очистки и
  настроек вместе с переводами.
- Авторы правил и скриптов очистки, настроек и переводов: проект **Chuyu-Team / Dism-Multi-language** — <https://github.com/Chuyu-Team/Dism-Multi-language>,
  а также все, кто присылал туда правила и переводы.
- Лицензия: **MIT**. Полный текст лежит рядом с данными:
  `dism-cleaner/assets/LICENSE-Dism-Multi-language.txt`, он же копируется в
  собранную папку программы.

## WinTweaker (Win-10-Tweaker)

- Что: требования и поведение вкладок «Настройки», «Службы», «Автозагрузка»,
  «Сведения»; импорт профиля версии 1.
- Автор: **kabzon93region** — <https://github.com/kabzon93region/Win-10-Tweaker>.
- Код не копировался: поведение реализовано заново по документации Windows и
  собственным требованиям проекта.

## Библиотеки Rust

| Библиотека | Авторы | Зачем | Лицензия |
|---|---|---|---|
| `eframe`, `egui`, `epaint`, `ecolor`, `emath` | Emil Ernerfeldt и участники <https://github.com/emilk/egui> | окно и элементы интерфейса | MIT OR Apache-2.0 |
| `raw-window-handle` | участники <https://github.com/rust-windowing/raw-window-handle> | доступ к системному окну | MIT OR Apache-2.0 |
| `roxmltree` | Yevhenii Reizner, <https://github.com/RazrFalcon/roxmltree> | разбор `Data.xml` | MIT OR Apache-2.0 |

Остальные зависимости подключаются этими библиотеками. Их список с версиями и
лицензиями можно получить командой в каталоге `dism-cleaner`:

```powershell
cargo tree --workspace --format "{p}: {l}"
```

Все лицензии в этом дереве совместимы с MIT: преобладают MIT и Apache-2.0, есть
Zlib и BSD. Исходники библиотек доступны на crates.io в указанных версиях.

## Шрифты

Встроенные шрифты `egui` (поставляются библиотекой `epaint_default_fonts`):

| Шрифт | Автор | Лицензия |
|---|---|---|
| Ubuntu-Light | Canonical | Ubuntu Font Licence 1.0 |
| NotoEmoji-Regular | Google | SIL Open Font License 1.1 |
| Hack-Regular | Source Foundry | Hack Open Font License |
| emoji-icon-font | участники проекта emoji-icon-font | MIT |

Тексты этих лицензий находятся в пакете `epaint_default_fonts` той же версии, что
указана в `Cargo.lock`.

## Благодарности

Отдельное спасибо авторам и участникам: Dism++ и Dism-Multi-language, WinTweaker,
egui, roxmltree, raw-window-handle, шрифтов Ubuntu, Noto Emoji, Hack и
emoji-icon-font, а также команде Rust и авторам документации Microsoft. Ссылки и
подробности — в разделе «Авторы и благодарности» в [README](README.md).

## Собственные материалы

- Значок программы (`dism-cleaner/assets/appicon.*`) нарисован для этого проекта
  скриптом `tools/make-icon.py`.
- Табличка поддержки в окне поддержки рисуется кодом, отдельных файлов изображений
  нет.
- Текст интерфейса и документация написаны для этого проекта.

## Чего здесь нет

В публичный архив не входят и не могут входить:

- оригинальные исполняемые файлы Dism++ (`original_dist/`) и любые их копии;
- материалы разбора этих файлов (`analysis/`);
- скачанные чужие архивы (`vendor/`, zip с исходными данными Dism++);
- личные наборы и журналы с этого компьютера.

Порядок сборки публичного архива и проверки описан в
[docs/36-public-export.md](docs/36-public-export.md).
