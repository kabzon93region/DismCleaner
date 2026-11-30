# Матрица переноса настроек Win-10-Tweaker

Инвентаризация второго проекта: что в нём есть, что из этого уже умеет Dism+++, что
предстоит проверить и что переносить нельзя. Составлено по данным каталога другого
проекта (`crates/tweaker-core/data/tweaks/*.json` и `i18n/ru.json`), а не по памяти.
Сгенерировано скриптом `tools/tweaker_inventory.ps1`; порядок разделов взят из его
каталога, названия — из его файла переводов.

## Как читать

- **ID** — идентификатор исходного проекта. Никогда не переименовывается.
- **Title** — русское название из его файла переводов.
- **Risk** — оценка источника: `low`, `medium`, `high`, `critical`.
- **Reboot** — нужна ли по мнению источника перезагрузка.
- **Our ID** — идентификатор настройки в Dism+++, когда она есть в программе. Пусто —
  ещё нет. Наши настройки сохраняют тот же ID, поэтому колонка повторяет исходный.
- **Status** — `inventory` значит «описано, но не проверено»; `ported` — настройка уже
  есть в программе (ключ и значения сверены с документацией Windows), но её ещё не
  включали и не возвращали на живой Windows 10 и 11; `verified` — прогон сделан на
  обеих системах с записью редакции и сборки. Совместимость обещается только для
  `verified`.

Колонки «Our ID» и «Status» заполняются не руками, а скриптом
`tools/tweaker_matrix_status.ps1` по каталогам программы (настройки и службы); `-Check` возвращает код 1,
если таблица разошлась с кодом. Так строка не может «стать проверенной» без
изменения в программе.

Правило переноса: поведение воспроизводится самостоятельно по спецификации и
документации Windows. Код, тесты, тексты и ресурсы другого проекта не копируются;
его правила чистой комнаты соблюдаются.

Правило переноса: поведение воспроизводится самостоятельно по спецификации и
документации Windows. Код, тесты, тексты и ресурсы другого проекта не копируются;
его правила чистой комнаты соблюдаются.

## Сводка

| Section | Records |
|---|---|
| Конфиденциальность | 17 |
| Службы | 24 |
| Интерфейс | 17 |
| Система | 18 |
| Контекстное меню | 15 |
| Приложения | 24 |
| Очистка | 17 |
| Оптимизация | 4 |
| Обслуживание | 6 |
| Сервис | 4 |
| **Total** | **146** |

## Записи

### Конфиденциальность

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| PRIV-01 | Рекламный идентификатор и реклама | medium |  | PRIV-01 | ported |
| PRIV-02 | Синхронизация настроек Windows | medium |  |  | inventory |
| PRIV-03 | Телеметрия Windows и Office | high | yes |  | inventory |
| PRIV-04 | Телеметрия NVIDIA | high |  |  | inventory |
| PRIV-05 | Сбор данных через планировщик | medium |  |  | inventory |
| PRIV-06 | Инвентаризация приложений | medium |  |  | inventory |
| PRIV-07 | Статистика использования приложений | medium |  |  | inventory |
| PRIV-08 | Рукописный ввод | medium |  | PRIV-08 | ported |
| PRIV-09 | Сетевые домены сбора данных | high |  |  | inventory |
| PRIV-10 | Запись поведения пользователя | medium |  |  | inventory |
| PRIV-11 | Геолокация | medium |  | PRIV-11 | ported |
| PRIV-12 | Отзывы (SIUF) | medium |  | PRIV-12 | ported |
| PRIV-13 | Обновление моделей речи | medium |  |  | inventory |
| PRIV-14 | Мониторинг системы (CDP) | high |  |  | inventory |
| PRIV-15 | Эксперименты Microsoft | medium |  |  | inventory |
| PRIV-16 | Службы диагностики | high | yes |  | inventory |
| PRIV-17 | Журнал событий диагностики | high |  |  | inventory |

### Службы

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| SVC-01 | Агент политики IPSec | high |  |  | inventory |
| SVC-02 | Модули ключей IPsec | high |  |  | inventory |
| SVC-03 | Узел службы диагностики | medium |  | SVC-03 | ported |
| SVC-04 | Узел системы диагностики | medium |  | SVC-04 | ported |
| SVC-05 | Центр обеспечения безопасности | critical | yes |  | inventory |
| SVC-06 | Центр Защитника Windows | critical | yes |  | inventory |
| SVC-07 | Темы | medium |  |  | inventory |
| SVC-08 | Кэш шрифтов | medium |  |  | inventory |
| SVC-09 | Веб-клиент | high |  |  | inventory |
| SVC-10 | DNS-клиент | high |  |  | inventory |
| SVC-11 | Сервер | high |  |  | inventory |
| SVC-12 | NetBIOS | high |  |  | inventory |
| SVC-13 | Центр обновления Windows | critical | yes |  | inventory |
| SVC-14 | Update Orchestrator | critical | yes |  | inventory |
| SVC-15 | Сенсорная клавиатура | medium |  | SVC-15 | ported |
| SVC-16 | Адаптер производительности WMI | medium |  | SVC-16 | ported |
| SVC-17 | Регистрация ошибок | medium |  | SVC-17 | ported |
| SVC-18 | Системные события | high |  |  | inventory |
| SVC-19 | Windows Search | medium |  | SVC-19 | ported |
| SVC-20 | Superfetch | medium |  | SVC-20 | ported |
| SVC-21 | Диспетчер печати | high |  |  | inventory |
| SVC-22 | Служба изображений | medium |  | SVC-22 | ported |
| SVC-23 | Службы датчиков | medium |  | SVC-23 | ported |
| SVC-24 | Геоположение | medium |  | SVC-24 | ported |

### Интерфейс

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| UI-01 | Цвет всплывающей подсказки | low |  |  | inventory |
| UI-02 | Классические шрифты | medium |  |  | inventory |
| UI-03 | Меньше кнопки заголовка | low |  |  | inventory |
| UI-04 | Убрать «Объёмные объекты» | medium |  |  | inventory |
| UI-05 | Убрать папки из «Этот компьютер» | low |  | UI-05 | ported |
| UI-06 | Убрать стрелки с ярлыков | low |  |  | inventory |
| UI-07 | Убрать «Ярлык для…» | low |  |  | inventory |
| UI-08 | Быстрое мерцание курсора | low |  | UI-08 | ported |
| UI-09 | Быстрое превью на панели задач | low |  |  | inventory |
| UI-10 | Прозрачность панели задач | low |  | UI-10 | ported |
| UI-11 | Показывать все значки в трее | low |  | UI-11 | ported |
| UI-12 | Настройка Проводника | medium |  |  | inventory |
| UI-13 | Классическое контекстное меню | low |  |  | inventory |
| UI-14 | Тонкая полоса прокрутки | low |  |  | inventory |
| UI-15 | Замедленная анимация по Shift | low |  |  | inventory |
| UI-16 | «Компьютер» на рабочем столе | low |  | UI-16 | ported |
| UI-17 | Восстанавливать окна папок | low |  | UI-17 | ported |

### Система

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| SYS-01 | Уведомление Центра безопасности | low |  |  | inventory |
| SYS-02 | Предупреждение при запуске exe | high |  |  | inventory |
| SYS-03 | Отключить Защитник и SmartScreen | critical | yes |  | inventory |
| SYS-04 | Отключить UAC | critical | yes |  | inventory |
| SYS-05 | Раскладка по Ctrl+Shift | medium |  |  | inventory |
| SYS-06 | Время отключения экрана блокировки | low |  |  | inventory |
| SYS-07 | Диагностика памяти | medium |  |  | inventory |
| SYS-08 | Teredo, ISATAP, IPv6 | high |  |  | inventory |
| SYS-09 | Cortana | medium |  |  | inventory |
| SYS-10 | Настройка Internet Explorer | medium |  |  | inventory |
| SYS-11 | Ярлыки «Перезагрузка» и «Обновить оболочку» | low |  |  | inventory |
| SYS-12 | Кэш файловой системы | medium |  |  | inventory |
| SYS-13 | Ускорить запуск | low |  |  | inventory |
| SYS-14 | История быстрого доступа | low |  | SYS-14 | ported |
| SYS-15 | Смайлики по Win+. | low |  |  | inventory |
| SYS-16 | Вернуть «Просмотр фотографий Windows» | medium |  |  | inventory |
| SYS-17 | Удалить OneDrive | critical | yes |  | inventory |
| SYS-AZ | Прокси-автоконфиг «АнтиЗапрет» | high |  |  | inventory |

### Контекстное меню

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| CTX-01 | Стать владельцем и получить полный доступ | low |  |  | inventory |
| CTX-02 | Полезные пункты в меню «Компьютер» | medium |  |  | inventory |
| CTX-03 | «Командная строка» в меню рабочего стола | low |  |  | inventory |
| CTX-04 | Пункты «Создать»: .cmd, .reg, .vbs | low |  |  | inventory |
| CTX-05 | «Показать/Скрыть системные папки» | medium |  |  | inventory |
| CTX-06 | «Копировать изображение в буфер» | low |  |  | inventory |
| CTX-09 | Разрешить/Запретить доступ в интернет | high |  |  | inventory |
| CTX-10 | «Удалить содержимое папки» | critical |  |  | inventory |
| CTX-11 | «Создать символическую ссылку» | low |  |  | inventory |
| CTX-12 | Открывать .nfo Блокнотом | low |  |  | inventory |
| CTX-13 | Убрать пункты Windows Media Player | medium |  |  | inventory |
| CTX-14 | Убрать задержку меню | low |  | CTX-14 | ported |
| CTX-15 | Удалить лишние пункты меню | medium |  |  | inventory |
| CTX-16 | Удалить пункты из «Создать» | low |  |  | inventory |
| CTX-17 | Улучшить «Персонализация» | low |  |  | inventory |

### Приложения

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| APP-01 | Магазин Windows | high |  |  | inventory |
| APP-02 | Просмотр фотографий | medium |  |  | inventory |
| APP-03 | Косынка | medium |  |  | inventory |
| APP-04 | OneNote | medium |  |  | inventory |
| APP-05 | Paint 3D | medium |  |  | inventory |
| APP-06 | 3D Builder | medium |  |  | inventory |
| APP-07 | Записки | medium |  |  | inventory |
| APP-08 | Xbox | high |  |  | inventory |
| APP-09 | Будильник и часы | medium |  |  | inventory |
| APP-10 | Диктофон | medium |  |  | inventory |
| APP-11 | Камера | medium |  |  | inventory |
| APP-12 | Карты | medium |  |  | inventory |
| APP-13 | Groove Music | medium |  |  | inventory |
| APP-14 | Люди | medium |  |  | inventory |
| APP-15 | Музыка | medium |  |  | inventory |
| APP-16 | Связь с телефоном | medium |  |  | inventory |
| APP-17 | Погода | medium |  |  | inventory |
| APP-18 | Получить справку | medium |  |  | inventory |
| APP-19 | Связь | medium |  |  | inventory |
| APP-20 | Skype | medium |  |  | inventory |
| APP-21 | Начало работы | medium |  |  | inventory |
| APP-22 | Сообщения | medium |  |  | inventory |
| APP-23 | Office Hub | medium |  |  | inventory |
| APP-24 | Отзывы | medium |  |  | inventory |

### Очистка

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| CLN-01 | Фоновые процессы и память | high |  |  | inventory |
| CLN-02 | Кэш игр и видеокарт | low |  |  | inventory |
| CLN-03 | Кэш установщиков | low |  |  | inventory |
| CLN-04 | Кэш браузеров | low |  |  | inventory |
| CLN-05 | Кэш эскизов и плиток | low |  |  | inventory |
| CLN-06 | Кэш Защитника | medium |  |  | inventory |
| CLN-07 | Кэш установок Windows | medium |  |  | inventory |
| CLN-08 | Кэш обновлений Windows | critical |  |  | inventory |
| CLN-09 | Системные журналы | medium |  |  | inventory |
| CLN-10 | Следы в реестре | medium |  |  | inventory |
| CLN-11 | Пустые системные папки | critical |  |  | inventory |
| CLN-12 | Файл гибернации | medium | yes |  | inventory |
| CLN-13 | Временные файлы | medium |  |  | inventory |
| CLN-14 | Диагностические журналы | medium |  |  | inventory |
| CLN-15 | Системные отчёты | medium |  |  | inventory |
| CLN-16 | Неиспользуемые языки | critical |  |  | inventory |
| CLN-17 | Права на служебные каталоги | high |  |  | inventory |

### Оптимизация

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| OPT-01 | Сжатие системных и программных файлов | high |  |  | inventory |
| OPT-02 | CompactOS | high |  |  | inventory |
| OPT-03 | Сжатие WinSxS | critical |  |  | inventory |
| OPT-04 | Очистка хранилища компонентов | medium |  |  | inventory |

### Обслуживание

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| FIX-01 | Меню загрузки F8 | medium | yes |  | inventory |
| FIX-02 | Пункт «Извлечь» для MSI | low |  |  | inventory |
| FIX-03 | Отключить предзапуск Edge | low |  |  | inventory |
| FIX-04 | Командная строка в меню папок | low |  |  | inventory |
| FIX-05 | NumLock при старте | low | yes |  | inventory |
| FIX-06 | Удалить битые ярлыки | medium |  |  | inventory |

### Сервис

| ID | Title | Risk | Reboot | Our ID | Status |
|---|---|---|---|---|---|
| BKP-01 | Точка восстановления | low |  |  | inventory |
| BKP-02 | Восстановление системы | medium |  |  | inventory |
| BKP-03 | Экспорт драйверов | low |  |  | inventory |
| BKP-04 | Импорт драйверов | high |  |  | inventory |


## Требования, которых нет в каталоге JSON

Эти возможности описаны в требованиях второго проекта, но записей в каталоге нет —
их нельзя получить из инвентаризации, нужно проектировать отдельно:

| Что | Откуда | Решение |
|---|---|---|
| Загрузка файлов на Imgur и файлообменники (CTX-07, CTX-08) | требования | Не переносить: сторонние загрузки и ключи. |
| Резервное копирование драйверов и импорт `.inf` (BKP-01…04) | требования | Отложено: отдельное решение, нужны драйверы и точка восстановления. |
| Обслуживание (FIX-01…06) | требования | Отложено: часть меняет загрузку и оболочку. |
| Автозагрузка, сведения о системе, VirusTotal, «О программе» | требования | Сведения о системе сделаны (вкладка «Сведения»), автозагрузка — вкладка «Запуск» → «Автозагрузка» (обратимое отключение); VirusTotal и «О программе» — очередь 3–4 плана 35. |
| Автоочистка при входе (CLN-START) | требования | Не переносить в первый выпуск: задача в планировщике. |
| Удаление старых драйверов и сжатие WinSxS (OPT-05, OPT-06) | требования | Не переносить: необратимо либо требует проверки подписи. |

## Что делать дальше

1. Пройти разделы «Конфиденциальность» и «Интерфейс»: они обратимы и проверяются на
   обычном ПК без переустановки.
2. Для каждой строки заполнить «Our ID», провести проверку на Windows 10 и 11,
   записать результат в отдельную таблицу прогонов.
3. Строки с риском `critical` переносить только отдельной задачей с предпросмотром и
   подтверждением, либо не переносить вовсе.
