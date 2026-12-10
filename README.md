# Volt

[![ci](https://github.com/ggshnikk-sudo/Volt/actions/workflows/ci.yml/badge.svg)](https://github.com/ggshnikk-sudo/Volt/actions/workflows/ci.yml)
[![release](https://github.com/ggshnikk-sudo/Volt/actions/workflows/release.yml/badge.svg)](https://github.com/ggshnikk-sudo/Volt/actions/workflows/release.yml)

**Volt** — система контроля версий для очень больших данных. Содержимое режется на
content-defined чанки, сжимается zstd, дельты VCDIFF хранятся отдельно, а метаданные
права, symlink, uid/gid, mtime и xattrs — в SQLite. На Windows вместо POSIX-xattr
сохраняются восстанавливаемые биты `FILE_ATTRIBUTE_*`.

> Родной формат Volt является источником истины. Git — необязательный мост; полные метаданные
> едут рядом с ним в `refs/notes/volt`.

---

## Возможности

- **FastCDC v2020 CDC**, а не фиксированные блоки: вставка/удаление байт в середине файла не перебивает все границы чанков.
- **Bounded memory** везде: потоковое чтение, сжатие, SQL-запись, bundle и Git-экспорт.
- **Метаданные как данные**: полный `mode`, uid/gid, mtime (ns), xattrs и Windows attributes попадают в коммит и diff.
- **История**: неизменяемые деревья, коммиты, refs, HEAD, branch, checkout, merge, conflicts, resolve.
- **Надёжность**: BLAKE3 на каждый чанк, `doctor`, самолечение битых/отсутствующих чанков, паки с индексом в SQL.
- **Дельты**: VCDIFF-кэш с выбором base по сходству чанков; полные чанки всегда остаются источником истины.
- **Перенос**: streaming bundle v1/v2, инкрементальные цепочки, шифрование, HTTP(S) push/pull, реестр копий.
- **Мост Git**: `libgit2` через `git2` для clone/push по HTTP(S), SSH и локальным Git-путям без привязки к хостингу, собственный потоковый reader для loose и packed Git-объектов. Внешний `git.exe` не нужен; `volt git fetch` остаётся legacy snapshot-загрузкой GitHub.
- **Двуязычный CLI**: `locale = "en" | "ru"` в `.volt/config.toml`, override через `VOLT_LOCALE`.
- **`.voltignore`**: те же правила, что у `.gitignore`, без нового синтаксиса.

---

## Установка

### Windows

Скачай `volt-setup.exe` из [Releases](https://github.com/ggshnikk-sudo/Volt/releases).
Установщик Inno Setup ставит `volt.exe` в `%ProgramFiles%\Volt` и по желанию:

- добавляет ярлык на рабочий стол;
- дописывает папку Volt в `PATH` текущего пользователя.

После установки открой новый терминал:

```powershell
volt --version
volt --help
```

### Debian / Ubuntu

```bash
sudo apt install ./volt_*_amd64.deb
volt --version
```

Имя файла зависит от версии и архитектуры; точный артефакт ищи в
[Releases](https://github.com/ggshnikk-sudo/Volt/releases).

### Linux AppImage

```bash
chmod +x Volt-x86_64.AppImage
./Volt-x86_64.AppImage --version
```

Если FUSE не настроен:

```bash
./Volt-x86_64.AppImage --appimage-extract-and-run --version
```

### Из исходников

```bash
cargo build --release --locked
./target/release/volt --help
```

на Windows:

```powershell
cargo build --release --locked
.\target\release\volt.exe --help
```

Требования: Rust 1.85+.

---

## Быстрый старт

```powershell
volt init my-data
cd my-data

volt add --all
volt commit -m "initial import"

volt status
volt diff
volt log
```

`volt init` создаёт `.volt` внутри выбранной папки. Команды ищут `.volt` от текущего
каталога вверх, поэтому работать нужно из каталога репозитория или его подпапки.

### Игнорирование: `.voltignore`

`.voltignore` — это `.gitignore` с другим именем. Синтаксис не изобретан заново:
поддерживаются комментарии `#`, экранирование, `!` для исключений, `/` для привязки
к каталогу файла правил, `/` на конце только для каталогов, `*`, `?`, классы символов
и `**`. Правила читаются из всех `.voltignore` в дереве; правила в подкаталогах имеют
больший приоритет, но не могут вернуть путь обратно, если родительский каталог
уже исключён.

```gitignore
# .voltignore
*.log
!important.log
build/
/root-only.txt
saves/**/cache.bin
```

```powershell
volt add --all
volt commit -m "snapshot without caches"
```

`volt add` не добавляет совпавшие пути — даже если путь указан явно.
`volt add --all` дополнительно удаляет из индекса уже добавленные игнорируемые пути,
поэтому один и тот же `.voltignore` можно применить к существующему репозиторию.
`volt status` не показывает игнорируемые untracked-файлы. Файлы, которые уже
попадали в коммит, остаются отслеживаемыми и отображаются в `diff`/`status` до тех
пор, пока `volt add --all` не удалит их из индекса. Сам `.voltignore` версионируется
как обычный файл, если не попал под собственное правило.

---

## Справочник команд

Глобальные флаги:

| Флаг | Назначение |
| --- | --- |
| `--verbose` | Подробный вывод; то же можно включить через `RUST_LOG=volt=debug`. |
| `--version` | Версия бинарника. |
| `--help` | Справка по команде. |

### Основные

| Команда | Что делает | Пример |
| --- | --- | --- |
| `volt init [PATH]` | Создать репозиторий. Путь по умолчанию — `.`. | `volt init .` |
| `volt add <PATH>...` | Чанковать, хэшировать, сжать и записать пути в SQL. | `volt add data.bin images/` |
| `volt add -A`, `volt add --all` | Добавить всё и удалить исчезнувшие пути из индекса. | `volt add --all` |
| `volt commit -m <MSG>` | Заморозить индекс в неизменяемый коммит. | `volt commit -m "batch 12"` |
| `volt status` | Показать staged / unstaged / untracked. | `volt status` |
| `volt diff` | HEAD → рабочее дерево. | `volt diff` |
| `volt diff --staged` | HEAD → индекс. | `volt diff --staged` |
| `volt log` | История коммитов, новые первыми. | `volt log` |
| `volt ls-files` | Список путей с сохранёнными метаданными. | `volt ls-files` |
| `volt hash <PATH>` | ID файла и число чанков без добавления. | `volt hash big.bin` |
| `volt tui [PATH]` | Открыть терминальный мини-IDE Volt. | `volt tui` |
| `volt config show` | Показать глобальный `~/.voltconfig/config.toml`. | `volt config show` |
| `volt config init` | Создать глобальный конфиг с настройками по умолчанию. | `volt config init` |
| `volt config set <KEY> <VALUE>` | Изменить одну настройку глобального конфига. | `volt config set locale ru` |

### Ветки, слияние, восстановление

| Команда | Что делает | Пример |
| --- | --- | --- |
| `volt branch` | Список веток. | `volt branch` |
| `volt branch <NAME>` | Создать ветку. | `volt branch feature` |
| `volt branch -d <NAME>` | Удалить ветку. | `volt branch -d feature` |
| `volt tag` | Список тегов с коммитом, типом и первой строкой сообщения. | `volt tag` |
| `volt tag <NAME> [REF]` | Создать lightweight-тег на `HEAD` или указанном коммите/ветке/теге. | `volt tag v1.0.0` |
| `volt tag -a <NAME> -m <MSG> [REF]` | Создать annotated-тег. `-m` без `-a` тоже делает тег annotated. | `volt tag -a v1.0.0 -m "release"` |
| `volt tag -d <NAME>` | Удалить тег локально. | `volt tag -d v1.0.0` |
| `volt checkout <BRANCH>` | Переключить HEAD и обновить рабочее дерево. | `volt checkout main` |
| `volt merge <REF>` | Fast-forward или merge-коммит с ближайшим общим предком. | `volt merge feature` |
| `volt merge -m <MSG>` | Сообщение merge-коммита. | `volt merge feature -m "merge feature"` |
| `volt merge --continue` | Завершить слияние после разрешения конфликтов. | `volt merge --continue` |
| `volt merge --abort` | Отменить слияние и вернуть дерево HEAD. | `volt merge --abort` |
| `volt merge --write-stages` | Положить base/ours/theirs в `.volt/conflicts/`. | `volt merge --write-stages` |
| `volt conflicts` | Список неразрешённых путей. | `volt conflicts` |
| `volt resolve --ours <PATH>...` | Взять версию HEAD. | `volt resolve --ours a.txt` |
| `volt resolve --theirs <PATH>...` | Взять версию сливаемой стороны. | `volt resolve --theirs a.txt` |
| `volt resolve --ours --all` | Разрешить все конфликты, взяв версию HEAD. | `volt resolve --ours --all` |
| `volt restore [PATH]...` | Восстановить пути из HEAD. | `volt restore a.txt` |
| `volt restore --source <REF>` | Восстановить из ветки/коммита/префикса хэша. | `volt restore --source 98a0a6e4` |
| `volt restore --force` | Перезаписать локальные изменения. | `volt restore --force` |

### Целостность и хранение

| Команда | Что делает | Пример |
| --- | --- | --- |
| `volt doctor` | Проверить каждый чанк по BLAKE3. | `volt doctor` |
| `volt gc` | Упаковать рыхлые чанки в паки. | `volt gc` |

`volt add` умеет лечить отсутствующие и повреждённые чанки из исходного файла,
а `restore` может откатиться к рыхлому чанку, если кадр в паке испорчен.

### Bundle и перенос

| Команда | Что делает | Пример |
| --- | --- | --- |
| `volt bundle create <FILE>` | Потоковый bundle с SQL-снимком, config, HEAD, refs и объектами. | `volt bundle create backup.volt` |
| `volt bundle create --base <FILE>...` | Инкрементальный bundle v2 относительно цепочки. | `volt bundle create delta.volt --base root.volt` |
| `volt bundle create --encrypt` | Argon2id + ChaCha20-Poly1305. | `volt bundle create secret.volt --encrypt` |
| `volt bundle verify <FILE>` | Проверить манифест и все записи. | `volt bundle verify backup.volt` |
| `volt bundle import <FILE> <DEST>` | Импортировать в новый worktree. | `volt bundle import backup.volt restored` |
| `volt bundle push <FILE> <URL>` | Проверить и загрузить по HTTP(S) через PUT. | `volt bundle push backup.volt https://host/b.volt` |
| `volt bundle pull <URL> <FILE>` | Скачать во staging, проверить, опубликовать. | `volt bundle pull https://host/b.volt b.volt` |

Общие опции bundle:

| Опция | Назначение |
| --- | --- |
| `--base <FILE>` | Повторяемый базовый bundle в порядке root → … → previous. |
| `--encrypt` | Только при создании: включить шифрование. |
| `--passphrase-env VAR` | Имя env-переменной с паролем; по умолчанию `VOLT_BUNDLE_PASSPHRASE`. |
| `--token-env VAR` | Имя env-переменной с токеном; по умолчанию `VOLT_BUNDLE_TOKEN`. |

Секреты **никогда** не принимаются в argv и не сохраняются в `.volt`.

### Реестр копий

| Команда | Что делает | Пример |
| --- | --- | --- |
| `volt bundle registry add <SOURCE>` | Проверить и зарегистрировать цепочку. | `volt bundle registry add backup.volt` |
| `volt bundle registry add --base ...` | Зарегистрировать цепочку с базовыми bundle. | `volt bundle registry add d.volt --base r.volt` |
| `volt bundle registry add --name NAME` | Короткое имя записи. | `volt bundle registry add b.volt --name nightly` |
| `volt bundle registry list` | Список с признаком доступности. | `volt bundle registry list` |
| `volt bundle registry pick` | Выбрать самую свежую доступную цепочку. | `volt bundle registry pick` |
| `volt bundle registry pick --manifest HEX` | Выбрать по финальному BLAKE3-манифесту. | `volt bundle registry pick --manifest 2c58…` |
| `volt bundle registry import <DEST>` | Импортировать лучшую запись в новый worktree. | `volt bundle registry import restored` |

Реестр живёт в `.volt/bundles.toml`, а вне репозитория — в `~/.volt/bundles.toml`.

### Lossy-мост Git

| Команда | Что делает | Пример |
| --- | --- | --- |
| `volt git export <DEST>` | Записать bare Git-репозиторий со стандартными loose-объектами. | `volt git export ../repo.git` |
| `volt git export --source REF` | Источник: ref, ветка или префикс хэша; по умолчанию `HEAD`. | `volt git export out.git --source main` |
| `volt git export --branch NAME` | Имя ветки в Git; по умолчанию имя ветки Volt. | `volt git export out.git --branch main` |
| `volt git export --email EMAIL` | Email автора; затем `VOLT_GIT_EMAIL`, иначе `volt@localhost`. | `volt git export out.git --email me@example.com` |
| `volt git import <SOURCE> <DEST>` | Создать Volt-репозиторий из локального Git-пути или URL с полной историей. | `volt git import repo.git restored` |
| `volt git import --reference REF` | Git- ref для импорта; по умолчанию `HEAD`. | `volt git import https://git.example.com/team/repo.git restored --reference main` |
| `volt git import --branch NAME` | Имя ветки в новом Volt-репозитории. | `volt git import repo.git restored --branch main` |
| `volt git clone <URL> <DEST>` | Клонировать Git-репозиторий по протоколу Git и импортировать всю историю в Volt. | `volt git clone https://git.example.com/team/repo.git restored` |
| `volt git clone --reference REF` | Git- ref для клона; по умолчанию `HEAD`. | `volt git clone https://git.example.com/team/repo.git restored --reference v1.2.3` |
| `volt git clone --branch NAME` | Имя ветки в новом Volt-репозитории. | `volt git clone https://git.example.com/team/repo.git restored --branch main` |
| `volt git push <URL>` | Экспортировать историю Volt и запушить её по протоколу Git. | `volt git push https://git.example.com/team/repo.git` |
| `volt git push --source REF` | Источник: ref, ветка или префикс хэша; по умолчанию `HEAD`. | `volt git push https://git.example.com/team/repo.git --source main` |
| `volt git push --branch NAME` | Имя ветки в Git; по умолчанию имя ветки Volt. | `volt git push https://git.example.com/team/repo.git --branch main` |
| `volt git push --email EMAIL` | Email автора; затем `VOLT_GIT_EMAIL`, иначе `volt@localhost`. | `volt git push https://git.example.com/team/repo.git --email me@example.com` |
| `volt git push --force` | Перезаписать ветку на remote, даже если там есть чужие коммиты или другая история. | `volt git push https://git.example.com/team/repo.git --force` |
| `volt git clone --token-env VAR` / `volt git push --token-env VAR` | Переменная с токеном; по умолчанию `VOLT_BUNDLE_TOKEN`, затем `VOLT_GIT_TOKEN` и OS keyring для хоста. | `volt git clone https://git.example.com/team/private.git dest --token-env MY_TOKEN` |
| `volt git fetch <URL> <DEST>` | Legacy-загрузка последнего коммита GitHub как одного Volt-коммита без родителей. | `volt git fetch https://github.com/BurntSushi/ripgrep ripgrep-volt` |
| `volt git fetch --reference REF` | Ветка, тег или SHA; по умолчанию ветка репозитория по умолчанию. | `volt git fetch https://github.com/OWNER/REPO dest --reference v1.2.3` |
| `volt git fetch --branch NAME` | Имя ветки в новом Volt-репозитории. | `volt git fetch https://github.com/OWNER/REPO dest --branch main` |
| `volt git fetch --token-env VAR` | Переменная с токеном для приватного репозитория; по умолчанию `VOLT_BUNDLE_TOKEN`. | `volt git fetch https://github.com/OWNER/PRIVATE dest --token-env MY_TOKEN` |

Через Git-объекты проходят содержимое, пути, бит executable и symlink-цели. Полный
`mode`, `uid/gid`, `mtime`, xattrs и `FILE_ATTRIBUTE_*` сохраняются в `refs/notes/volt`
по SHA Git-коммита и передаются вместе с веткой при `push`, `clone` и `import`.
Репозиторий без notes импортируется с нейтральными метаданными, как раньше. Volt-ID при
импорте всегда пересчитываются в отдельном домене хэша, а Git SHA хранятся в `git_sha_map`.
Annotated- и lightweight-теги переносятся через `refs/tags/*`: аннотация (tagger, время,
сообщение) хранится в `git_tags`, lightweight-тег остаётся только ref'ом. Теги создаются
командой `volt tag` (lightweight) или `volt tag -a -m` (annotated) и удаляются `volt tag -d`.
Вложенные теги разворачиваются до коммита; теги на tree/blob и коммиты вне переносимой
истории пропускаются. `push` отправляет теги вместе с веткой, а перезапись существующего
тега требует `--force`.

`volt git import <локальный путь>` импортирует всю историю предков. `volt git import <URL>`
и `volt git clone` клонируют любой Git-URL через `libgit2` (`git2`) во временный
bare-каталог, затем импортируют всю историю в Volt. REST API и codeload в этом пути
больше не используются. packed objects и дельта-цепочки читает собственный
потоковый reader в `src/git_pack.rs`; `git cat-file`, `git clone` и другие внешние
процессы не запускаются.

`volt git push` экспортирует историю Volt во временный bare-репозиторий и отправляет
ветку через `libgit2`. Транспорт не привязан к конкретному хостингу: подходят HTTP(S),
SSH и локальные Git-пути. Без явного токена Volt читает OS keyring для хоста из URL
(например, credential, сохранённый Git Credential Manager). Токен из `--token-env`,
`VOLT_GIT_TOKEN` или keyring передаётся только через окружение или credential store;
в argv и `.volt/config.toml` он не попадает. Для SSH используются `VOLT_SSH_KEY`,
`VOLT_SSH_PASSPHRASE` и `SSH_AUTH_SOCK`; внешний `ssh.exe` не вызывается.
Если на remote другая история или коммиты, которых нет локально, push по умолчанию
отклоняется; `--force` явно перезаписывает ветку.

Назначением clone/import может быть новый пустой каталог или уже созданный
`volt init <path>` репозиторий без коммитов и файлов в worktree; репозиторий
с историей и непустая папка не перезаписываются.

```powershell
# Полная история Git через нативный протокол
volt git clone https://git.example.com/team/repo.git repo-volt
cd repo-volt
volt log

# Конкретный ref и своя ветка Volt
volt git clone https://git.example.com/team/repo.git restored --reference v1.2.3 --branch main

# Приватный репозиторий: токен уже в окружении CI или в OS keyring
volt git clone https://git.example.com/team/private.git private-volt

# Явная переменная с токеном, если его нет в keyring
volt git clone https://git.example.com/team/private.git private-volt --token-env MY_TOKEN

# Публикация Volt-истории в Git
cd my-data
volt git push https://git.example.com/team/repo.git --branch main --email volt@example.test
```

`volt git fetch` оставлен для обратной совместимости. Он по-прежнему читает GitHub
REST и создаёт один snapshot-коммит без родителей из Git.

---

## Примеры

### CDC: вставка байта не перебивает весь файл

FastCDC находит границы по содержимому. Тест в `src/chunking.rs` вставляет 1 байт
в 8 МиБ псевдослучайных данных и проверяет, что сохраняются все чанки, кроме максимум двух.

```rust
let before = split(&data, &config);
let mut changed = data.clone();
changed.splice(64..64, [7u8]);
let after = split(&changed, &config);
// intersection(before, after) >= before.len() - 2
```

### Метаданные участвуют в diff

```powershell
# Unix
chmod 750 data.bin
volt status
volt diff

# Windows: скрытый и архивный биты
attrib +h +a data.bin
volt status
volt diff
```

`chmod` и `FILE_ATTRIBUTE_*` видны как отдельные `metadata`-изменения, даже если
содержимое файла не тронуто.

### Инкрементальный и шифрованный backup

```powershell
# root
volt bundle create root.volt

# delta относительно root
volt bundle create delta.volt --base root.volt

# зашифрованная цепочка
$env:VOLT_BUNDLE_PASSPHRASE = 'correct horse battery staple'
volt bundle create secret-root.volt --encrypt
volt bundle create secret-delta.volt --encrypt --base secret-root.volt
volt bundle verify secret-delta.volt --base secret-root.volt
```

Пароль из env можно переопределить: `--passphrase-env MY_PASS_VAR`.

### Сеть и реестр

```powershell
$env:VOLT_BUNDLE_TOKEN = '...'
volt bundle push root.volt https://example.com/bundles/root.volt
volt bundle pull https://example.com/bundles/root.volt pulled.volt

volt bundle registry add pulled.volt --name nightly
volt bundle registry list
volt bundle registry pick --manifest 2c58…
volt bundle registry import restored
```

### Локализация

```powershell
# в .volt/config.toml
# locale = "ru"

$env:VOLT_LOCALE = 'en'
volt status
```

---

## Живой пример: импорт крупного проекта в Volt

Ниже — реальный лог прогона на [ripgrep](https://github.com/BurntSushi/ripgrep):
231 файл, 79 593 строки. Сначала снимается snapshot в Git с loose-объектами,
затем он импортируется через `volt git import`, правится один файл, делается
второй коммит, чанки упаковываются, создаётся bundle и снова выполняется
lossy-экспорт в Git; для plain Git без notes импорт остаётся lossy. Внешний
`git fsck --strict` подтверждает корректность объектов.

```text
PS> volt git import source volt-ripgrep --reference HEAD --branch main
Imported 1 commit(s) from Git d989f33e4b03d39a58fa801bca773110d392a87e into a new Volt repository at C:\Users\KDFX Modes\AppData\Local\Temp\opencode\volt-live-demo\volt-ripgrep.
Git bridge is lossy: uid/gid, mtime, xattrs and Windows attributes are not preserved.
PS> cd volt-ripgrep; volt log
98a0a6e417c6c8d3  1796033685  Volt Demo  ripgrep snapshot for Volt demo

PS> volt add --all
Added 230 file(s), 59 dir(s), 1 symlink(s): 1 new chunk(s) / 230 total, 7.8 KiB newly stored
PS> volt commit -m "add Volt demo note"
Committed ec9ab64f8d3766d4 — 290 path(s): add Volt demo note
PS> volt status
Working tree clean.
PS> volt log
ec9ab64f8d3766d4  1796033874  KDFX Modes  add Volt demo note
98a0a6e417c6c8d3  1796033685  Volt Demo  ripgrep snapshot for Volt demo

PS> volt doctor
Checked 210 chunk(s): 0 missing, 0 corrupt
Repository looks healthy.
PS> volt gc
Packed 210 chunk(s) into 1 pack(s), 720.7 KiB written; removed 210 loose file(s)
PS> volt doctor
Checked 210 chunk(s): 0 missing, 0 corrupt
Repository looks healthy.
PS> volt bundle create ..\demo.volt
Bundle written: 4 entry/entries, 1.2 MiB; merge state excluded
PS> volt bundle verify ..\demo.volt
Bundle OK: 4 entry/entries, 1.2 MiB
PS> volt git export ..\demo.git --branch main --email volt@example.test
Exported 2 commit(s) to Git at C:\Users\KDFX Modes\AppData\Local\Temp\opencode\volt-live-demo\demo.git on main (151bd2761e2dfae3c520e96254468b76233a8623).
Bridge metadata preserved through refs/notes/volt: mode, uid/gid, mtime, xattrs and Windows attributes.
PS> volt git import ..\demo.git demo-roundtrip
Imported 2 commit(s) from Git 151bd2761e2dfae3c520e96254468b76233a8623 into a new Volt repository at C:\Users\KDFX Modes\AppData\Local\Temp\opencode\volt-live-demo\demo-roundtrip.
Bridge metadata preserved through refs/notes/volt: mode, uid/gid, mtime, xattrs and Windows attributes.
```

Что здесь видно:

- адаптация метаданных после импорта заняла один новый чанк; остальные 229
  записей файлов переиспользовали уже существующие чанки;
- `doctor` проверяет все 210 чанков по BLAKE3;
- `gc` превращает их в один пак без потери проверяемости;
- bundle укладывается в 1.2 МиБ и проходит верификацию;
- `volt git import` читает экспортированный bare Git обратно в Volt без внешнего `git`.

### Legacy-проверка: GitHub → Volt без внешнего `git`

Отдельно проверяется путь `volt git fetch`: Volt сам запрашивает GitHub REST,
читает streaming tar.gz и собирает родной коммит. Реальный вывод после релиза `v0.1.2`
с уже инициализированным пустым репозиторием:

```text
PS> volt init ./; volt git fetch https://github.com/ggshnikk-sudo/Volt ./
Imported 1 commit(s) from Git 9f2e0e28b267546c83fd05fc131d4a7a77f80d31 into a new Volt repository at ./.
Git bridge is lossy: uid/gid, mtime, xattrs and Windows attributes are not preserved.
GitHub fetch is snapshot-only: the Volt commit has no Git parents.
PS> volt status; volt log
Working tree clean.
572f1f9c0b7ad7f5  1796040872  KDFX Modes  fix: fetch GitHub snapshots into an initialized empty repo
```

Исходный Git SHA хранится в `git_sha_map`, а рабочее дерево сразу чистое —
`status` не показывает расхождений между snapshot и локальными метаданными.

---

## TUI и глобальный конфиг

`volt tui` открывает мини-IDE в терминале: вкладки `Статус`, `Журнал`, `Ветки` и `Файлы`,
строку репозитория/ветки, справку по клавишам и живую тему. В TUI можно:

- `a` — добавить всё в индекс;
- `c` — закоммитить с сообщением;
- `b` — создать ветку;
- `r` — обновить данные, `?` — помощь, `q`/`Esc` — выход;
- `Tab`/`Shift+Tab`, `h`/`l` или `1`–`4` — переключение вкладок;
- `j`/`k` или стрелки — прокрутка.

Горячие клавиши привязаны к физическим клавишам, а не к символу раскладки: в русской
ЙЦУКЕН `ф`/`с`/`и`/`й` работают как `a`/`c`/`b`/`q`. На Windows дополнительно
учитывается активная раскладка, поэтому другие нелатинские раскладки, включая
фонетические, тоже не ломают управление. Ввод сообщения коммита и имени ветки
остаётся как есть.

TUI читает глобальный конфиг `~/.voltconfig/config.toml` и подписывается на изменения файла:
если сохранить конфиг во время работы, тема, язык, звуки и прогресс подхватятся без перезапуска.
Язык определяется так: `VOLT_LOCALE` → глобальный конфиг → конфиг репозитория → `en`.
Невалидный или отсутствующий `locale` всегда даёт английский.

```toml
locale = "ru"

[ui]
theme = "volt-dark" # или "volt-light"
show_help = true

[sounds]
enabled = false
volume = 60
on_success = true
on_error = true
success_file = "" # необязательный свой WAV
error_file = ""

[progress]
enabled = true
```

`volt config set` меняет значения без ручного редактирования:

```powershell
volt config set locale ru
volt config set ui.theme volt-light
volt config set sounds.enabled true
volt config set sounds.volume 40
volt config set sounds.success_file "C:\Sounds\done.wav"
volt config set progress.enabled false
```

Volt проигрывает собственные короткие WAV-звуки: мягкий восходящий аккорд для успеха и
тихий низкий двойной удар для ошибки. Это не терминальный bell и не системные
«пипикалки» DE. `volume` реально масштабирует PCM-сэмплы; `success_file` и `error_file`
позволяют подставить свои WAV (относительные пути ищутся от `~/.voltconfig`). На Windows
звук идёт через `winmm`, на macOS — через `afplay`, на Linux — через первый доступный
`paplay`/`pw-play`/`aplay`/`play`. Если плеера нет, звук тихо пропускается.
Долгие операции (`add`, `commit`, `doctor`, `gc`, bundle и Git-мост) показывают живой
спиннер, если `progress.enabled = true`. На Windows Volt также отключает QuickEdit/Insert
у консольного ввода, чтобы клик мышью не оставлял команду «висеть» до нажатия Enter.

## Как устроено

1. **Chunking.** `fastcdc` v2020 (`FastCDC`/`StreamCDC`), минимум 256 КиБ, средний 1 МиБ, максимум 4 МиБ. Границы зависят от байтов, а не от позиции.
2. **Хэши.** `BLAKE3("volt-chunk-v1\0" || data)`, `BLAKE3("volt-file-v1\0" || size || chunk_hashes)`, дерево и коммит — тоже domain-separated BLAKE3.
3. **Сжатие.** zstd level 3; дельты VCDIFF хранятся отдельно и никогда не перезаписывают базовые чанки.
4. **SQL.** SQLite/WAL хранит `entries`, `chunks`, `files`, `file_chunks`, `deltas`, `packs`, `pack_chunks`, `trees`, `tree_entries`, `commits`, `commit_parents`, `refs`, `merge_*`, `git_sha_map`.
5. **История.** Коммит замораживает текущий индекс в `tree_entries`; refs и HEAD живут в SQL. Single-parent ID сохранены как есть; импортированные коммиты используют домен `volt-git-import-commit-v1\0`.
6. **Поток.** Параллельные воркеры читают/хэшируют/сжимают, один SQL-писатель фиксирует результат. Очереди ограничены, расход памяти не растёт с размером файла.

Подробности — в [DESIGN.md](DESIGN.md) и [ADR](docs/adr/).

---

## CI и релизы

- `.github/workflows/ci.yml` — `fmt`, `clippy -D warnings`, `test`, `build` на Ubuntu и Windows.
- `.github/workflows/release.yml` — при теге `v*` или вручную (`workflow_dispatch`) собирает:
  - `volt-setup.exe` — Windows-установщик Inno Setup;
  - `volt_*.deb` — Debian/Ubuntu-пакет через `cargo-deb`;
  - `Volt-x86_64.AppImage` — portable Linux-сборка через linuxdeploy/appimagetool.

Артефакты прикрепляются к GitHub Release с авто-notes. Выпуск
[v1.0.0](https://github.com/ggshnikk-sudo/Volt/releases/tag/v1.0.0) собирается тем же
workflow: `volt-setup.exe`, `volt_1.0.0-1_amd64.deb` и `Volt-x86_64.AppImage`.
Предыдущий проверенный выпуск
[v0.3.0](https://github.com/ggshnikk-sudo/Volt/releases/tag/v0.3.0) содержит
`volt-setup.exe` (5.8 МиБ, SHA256 `8dc186c4e35d19ba66c53fcbb1241513138223fc24e69ef76a9dbc8462ebc4c6`),
`volt_0.3.0-1_amd64.deb` (5.6 МиБ, SHA256 `542d0b2dfb9647dfec99792f358640bff6ff0cc0a44c6801180e38b32e5165bc`)
и `Volt-x86_64.AppImage` (7.7 МиБ, SHA256 `b10baa1f1585ba3ec05c566a07b19382a3a1eaaa6464147fc2db9c86d10bb758`).
Все три задания сборки и публикация релиза зелёные; предыдущие выпуски остаются доступными
в [Releases](https://github.com/ggshnikk-sudo/Volt/releases).

### v1.0.0

- Git-мост стал полностью lossless для путей: имена в tree хранятся как raw bytes и переживают import/export, включая не-UTF-8; на Windows материализация lossy-UTF-8, но база и Git-экспорт точны.
- Submodules переносятся как gitlinks (`kind = "gitlink"`, mode `160000`): импорт создаёт пустой каталог и сохраняет SHA вложенного коммита, содержимое не выкачивается, URL из `.gitmodules` не интерпретируется.
- Annotated- и lightweight-теги переносятся через `refs/tags/*`, а метаданные — через `refs/notes/volt`; появилась команда `volt tag`.
- Автоматическая миграция старых баз: TEXT-пути пересобираются в BLOB без потери данных, `FORMAT_VERSION` остаётся `1`.
- Полный Git-транспорт без внешнего `git`: clone/push/import по протоколу, packed objects и delta-цепочки читает встроенный Rust-reader.

### v0.3.0

- Встроенные фирменные WAV-звуки вместо терминального bell: мягкий восходящий аккорд для успеха и тихий низкий двойной удар для ошибки.
- `sounds.volume` реально масштабирует PCM; `sounds.success_file` и `sounds.error_file` позволяют подставить свои WAV.
- Воспроизведение без внешних ассетов: `winmm` на Windows, `afplay` на macOS, `paplay`/`pw-play`/`aplay`/`play` на Linux.
- Исходники и генератор звуков лежат в `assets/sounds/`; сторонних сэмплов из Windows или GNOME нет.

### v0.2.2

- На Windows TUI сначала сопоставляет введённый символ с физической клавишей по активной раскладке, поэтому работают не только стандартная ЙЦУКЕН, но и фонетические и другие нелатинские раскладки.
- Русская ЙЦУКЕН остаётся запасным вариантом, если Windows не знает введённый символ.

### v0.2.1

- Управление в TUI больше не зависит от раскладки: `ф`/`с`/`и`/`й` и другие кириллические клавиши работают как `a`/`c`/`b`/`q`, а на Windows активная раскладка сопоставляется с физической клавишей.
- Ввод сообщения коммита и имени ветки по-прежнему принимает любые символы.
- Справка TUI явно сообщает, что горячие клавиши работают в любой раскладке.

### v0.2.0

- Добавлен `volt tui`: ratatui/crossterm мини-IDE с вкладками статуса, журнала, веток и файлов, действиями `add`/`commit`/`branch`, справкой и цветными темами.
- Глобальный конфиг `~/.voltconfig/config.toml`: язык, тема, звуки и прогресс. TUI подхватывает изменения конфига на лету через `notify`.
- `volt config show|init|set` для управления глобальными настройками без ручного TOML.
- Живые спиннеры `indicatif` у длительных команд; звуковые уведомления по успеху/ошибке.
- На Windows отключаются QuickEdit и Insert у консольного ввода: клик мышью больше не заставляет команду ждать Enter.
- Язык CLI/TUI: `VOLT_LOCALE` → глобальный конфиг → конфиг репозитория → `en`; невалидный `locale` даёт `en`.

### v0.1.5

- `volt git push --force` явно перезаписывает ветку на remote, даже если там другая история или чужие коммиты.
- Без `--force` push по-прежнему отклоняется, когда обновление не fast-forward.

### v0.1.4

- `volt git clone <URL> <DEST>` клонирует любой Git-URL по протоколу и импортирует всю историю в Volt.
- `volt git push <URL>` экспортирует Volt-историю во временный bare Git и пушит ветку по Git-протоколу.
- `volt git import <URL>` теперь тоже использует Git-протокол и полную историю, не REST snapshot.
- HTTP(S)-транспорт не привязан к хостингу: схема, хост и пользователь берутся из URL, OS keyring ищется для этого хоста.
- Packed objects и delta-цепочки читает собственный Rust-reader; внешний `git` не требуется ни для clone/push, ни для импорта.

Этот репозиторий публикуется **через Volt**: исходники версионируются Volt-коммитом,
экспортируются через `volt git export`, а для публикации используется обычный
Git-транспорт. CI не заменяет Volt — он только строит установщики из экспортированного
дерева.

---

## Ограничения v1

- Device/FIFO не поддерживаются: явная ошибка с подсказкой.
- Mtime симлинков не хранится — API не позволяет его восстановить.
- `.gitignore` не читается напрямую: Volt использует `.voltignore` с тем же синтаксисом.
- Submodules переносятся как gitlinks: импорт создаёт пустой каталог и хранит SHA вложенного коммита, но не выкачивает его содержимое и не читает URL из `.gitmodules`; отдельной команды `volt submodule` нет.
- Git-мост хранит пути дерева как raw bytes и переживает import/export не-UTF-8 имён без потерь; annotated- и lightweight-теги переносятся, но SHA tag-объекта и GPG-подпись при экспорте пересоздаются. Packed objects читаются встроенным Rust-reader. На Windows не-UTF-8 имя материализуется lossy-UTF-8 (NTFS — UTF-16), но база и Git-экспорт остаются точными.
- Удалённый `git fetch` работает только с GitHub и импортирует один snapshot без истории; для полной истории используйте `volt git clone`.
- Полная кросс-проверка Android заблокирована отсутствующим Android clang для `zstd-sys`.

---

## Технологии

Rust 1.85+, `fastcdc` v2020, `blake3`, `zstd`, `oxidelta` (VCDIFF),
`rusqlite` (bundled SQLite, WAL), `rayon`, `crossbeam-channel`, `clap`, `argon2`,
`chacha20poly1305`, `ureq`, `flate2` (Git-объекты и streaming tar.gz),
`tar`, `serde_json` (GitHub REST), `git2`/`libgit2` (Git-транспорт),
`keyring` (credential из OS keyring). Внешний `git` не вызывается; `memmap2` не используется.

Лицензия: MIT OR Apache-2.0. Смотри [LICENSE-MIT](LICENSE-MIT) и `Cargo.toml`.
