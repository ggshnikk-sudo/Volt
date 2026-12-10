# ADR-0021: raw-bytes пути в дереве и мосте Git

- Статус: принято
- Дата: 2026-12-10

## Контекст

ADR-0016, ADR-0018, ADR-0019 и ADR-0020 сделали мост lossless для метаданных, тегов и
submodules. Имена в Git-дереве при этом оставались строками UTF-8: путь читался через
`String`, а при экспорте — через `to_string_lossy()`. Git же хранит имена как
произвольные байты, и `caf\xe9.txt` (Latin-1 имя) после такого преобразования
превращался в `caf\u{fffd}.txt`. Импорт терял имя, экспорт записывал другой blob, а
повторный `clone` уже не совпадал с оригиналом. Это нарушает требование полной
совместимости моста: не-UTF-8 tree names должны переживать import/export без потерь.

Проблема глубже CLI: путь — это ключ во всех таблицах метаданных (`entries`,
`tree_entries`, `merge_conflicts`, `merge_entries`) и в notes-формате. Пока ключ был
`TEXT`, SQLite хранил только валидный UTF-8.

## Решение

- **Тип `RawPath`.** Добавлен `src/path.rs`: обёртка над `Vec<u8>` с разделителем `/`.
  `RawPath::from_bytes` проверяет путь (непустой, без NUL, без пустых/`.`/`..`
  компонентов, без `.volt` в корне), `from_worktree` собирает байты из `Path` и
  пропускает ведущий `Component::CurDir`, `display()` печатает валидный UTF-8 как есть,
  а некорректные байты — как `\xNN`. `to_os_string()` на Unix сохраняет байты точно,
  на Windows использует lossy UTF-8 (см. ниже).
- **Схема.** Колонки `path` в `entries`, `tree_entries`, `merge_conflicts`,
  `merge_entries` объявлены как `BLOB`. `EntryRow.path` и все публичные структуры
  (`Change`, `Conflict`, `GitImportedEntry`, `TreeEntry.name`) используют `RawPath`.
- **Миграция.** `Db::open` проверяет `PRAGMA table_info(entries)`; если `path` не
  `BLOB`, таблицы пересобираются с `CAST(path AS BLOB)`. Данные не теряются: UTF-8
  строки становятся теми же байтами. `FORMAT_VERSION` остаётся `1`, потому что формат
  не меняется — меняется только тип колонки.
- **История и merge.** `history::tree_hash` и `compare` работают с байтами пути;
  сравнение и сортировка идут по байтам, поэтому `caf\xe9` и `caf\xc3\xa9` — разные
  записи.
- **Мост Git.** `GitRepo::read_tree`/`write_tree` и `Repo::git_read_tree_recursive`/
  `git_write_node` читают и пишут имена как байты: длина и содержимое имени берутся
  из сырого буфера tree-объекта, без промежуточной строки. Notes `volt-bridge-v1` не
  изменился: пути в нём уже были length-prefixed bytes.
- **Сканирование и восстановление.** `worktree::normalize`/`absolute`,
  `Repo::scan_worktree`/`scan_paths`, `restore`, `apply_tree`, `resolve` и
  `git_materialize` работают с `RawPath`. Корень рабочего дерева не порождает запись:
  пустой относительный путь не является `RawPath`.

## Причины

- Байты — единственное представление, в котором Git-имена переживают import/export
  без искажений; строковое промежуточное представление неизбежно теряет данные.
- `BLOB` в SQLite хранит байты как есть, а `CAST(path AS BLOB)` даёт честную миграцию
  без потерь для уже существующих репозиториев.
- Экранированный `display()` не ломает терминал и остаётся однозначным: `\xe9` не
  может быть валидной частью UTF-8 имени в этом контексте.

## Последствия

- `src/path.rs`: `RawPath`, валидация, экранирование, `components`/`starts_with`/
  `strip_prefix`, тесты на не-UTF-8 и компонентные префиксы.
- `src/meta/schema.sql`, `src/meta/db.rs`: `BLOB`-колонки, `migrate_text_paths`/
  `migrate_path_tables`, чтение/запись через `path.as_bytes()`, тесты
  `migrates_legacy_text_paths_to_blob` и `blob_paths_keep_non_utf8_bytes`.
- `src/git.rs`, `src/git_bridge.rs`, `src/history.rs`, `src/worktree.rs`,
  `src/repo.rs`, `src/tui.rs`, `src/main.rs`: переход на `RawPath`, вывод через
  `display()`.
- `tests/pipeline.rs`: `git_import_preserves_non_utf8_tree_names` (Unix) проверяет,
  что импорт материализует `caf\xe9.txt` точным байтовым именем и что повторный
  экспорт сохраняет имя. `src/repo.rs`:
  `git_export_preserves_non_utf8_tree_names` проверяет запись tree на всех платформах.
- **Ограничение Windows.** Имена в NTFS — UTF-16, поэтому произвольный не-UTF-8 байт
  нельзя представить как имя файла. На Windows материализация использует lossy UTF-8;
  база и экспорт Git при этом остаются точными. Полная байтовая материализация
  доступна только на Unix.
- Non-UTF-8 имена tag/ref по-прежнему вне области: raw-bytes распространяются только
  на пути tree. Отдельная задача для будущего расширения моста.
