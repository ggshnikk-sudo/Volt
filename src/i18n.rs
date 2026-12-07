//! Small, explicit message table. No runtime locale loading: two languages, one binary.
//! `VOLT_LOCALE=en|ru` overrides; otherwise `.volt/config.toml` decides.

use serde::{Deserialize, Serialize};

use crate::error::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    #[default]
    En,
    Ru,
}

impl Locale {
    pub fn from_env() -> Option<Self> {
        match std::env::var("VOLT_LOCALE")
            .ok()?
            .to_ascii_lowercase()
            .as_str()
        {
            "en" | "english" => Some(Self::En),
            "ru" | "russian" | "русский" => Some(Self::Ru),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Key {
    Initialized,
    FormatInfo,
    Added,
    Deltas,
    Skipped,
    Ignored,
    LsHeader,
    HashInfo,
    Repaired,
    DoctorChecked,
    DoctorHealthy,
    DoctorFailed,
    BundleCreated,
    BundleVerified,
    BundleImported,
    BundleSkipped,
    BundleChain,
    BundleEncrypted,
    BundlePushed,
    BundlePulled,
    NetworkError,
    HintNetwork,
    RegistryAdded,
    RegistryEntryLine,
    RegistryPicked,
    RegistryImported,
    RegistryNoMatch,
    RegistryError,
    HintRegistry,
    Packed,
    NoLoose,
    Committed,
    IndexRemoved,
    MergeFastForward,
    MergeUpToDate,
    MergeClean,
    MergeConflicts,
    MergeAborted,
    MergeConflictLine,
    ConflictResolved,
    ConflictSideOurs,
    ConflictSideTheirs,
    ResolveResolved,
    StagesWritten,
    ConflictsHeading,
    ConflictsNone,
    ConflictKind,
    ConflictContent,
    ConflictMode,
    ConflictUid,
    ConflictGid,
    ConflictMtime,
    ConflictSymlinkTarget,
    ConflictXattrs,
    ConflictDeleteModify,
    ConflictAddAdd,
    StatusStaged,
    StatusUnstaged,
    StatusUntracked,
    StatusClean,
    DiffNoChanges,
    NoCommits,
    LogLine,
    ChangeLine,
    ChangeAdded,
    ChangeDeleted,
    ChangeContent,
    ChangeMetadata,
    ChangeType,
    DetailAdded,
    DetailDeleted,
    DetailContent,
    DetailMetadata,
    DetailXattrs,
    DetailOwnership,
    DetailMtime,
    DetailType,
    BranchCreated,
    BranchDeleted,
    BranchListLine,
    TagCreated,
    TagDeleted,
    TagListLine,
    TagAnnotated,
    TagLightweight,
    NoTags,
    CheckedOut,
    Restored,
    MetadataSkipped,
    NotARepo,
    AlreadyExists,
    DestinationNotEmpty,
    OutsideRepo,
    UnsupportedKind,
    Config,
    Delta,
    Walk,
    Io,
    Sqlite,
    Toml,
    Integrity,
    EmptyCommit,
    InvalidPath,
    InvalidRef,
    BranchExists,
    BranchNotFound,
    CurrentBranch,
    DirtyWorktree,
    Xattr,
    CommitNotFound,
    PathNotInCommit,
    MergeInProgress,
    NoMergeInProgress,
    NoMergeBase,
    UnresolvedConflicts,
    ResolveSide,
    PathNotConflicted,
    Bundle,
    Chunker,
    Pipeline,
    HintInit,
    HintExists,
    HintDestinationNotEmpty,
    HintUnsupported,
    HintConfig,
    HintDelta,
    HintStage,
    HintDirty,
    HintBranch,
    HintCommit,
    HintXattr,
    HintMergeInProgress,
    HintUnresolved,
    HintNoMergeBase,
    HintResolveSide,
    HintPathNotConflicted,
    HintBundle,
    GitExported,
    GitImported,
    GitCloned,
    GitTags,
    GitPushed,
    GitLossy,
    GitMetadata,
    GitRemoteSnapshot,
    GitError,
    HintGit,
    ConfigShown,
    ConfigCreated,
    ConfigSet,
    ConfigInvalid,
    ProgressAdd,
    ProgressCommit,
    ProgressGitExport,
    ProgressGitImport,
    ProgressGitPush,
    ProgressDoctor,
    ProgressGc,
    ProgressBundle,
    Done,
}

#[derive(Debug, Default)]
pub struct Vars(Vec<(&'static str, String)>);

impl Vars {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(mut self, name: &'static str, value: impl ToString) -> Self {
        self.0.push((name, value.to_string()));
        self
    }
}

fn template(locale: Locale, key: Key) -> &'static str {
    match (locale, key) {
        (Locale::En, Key::Initialized) => "Initialized empty Volt repository in {path}",
        (Locale::Ru, Key::Initialized) => "Пустой репозиторий Volt создан: {path}",
        (Locale::En, Key::FormatInfo) => {
            "format v{version}; chunking {chunking}; compression {compression}"
        }
        (Locale::Ru, Key::FormatInfo) => {
            "формат v{version}; чанкование {chunking}; сжатие {compression}"
        }
        (Locale::En, Key::Added) => {
            "Added {files} file(s), {dirs} dir(s), {symlinks} symlink(s): {new} new chunk(s) / {total} total, {size} newly stored"
        }
        (Locale::Ru, Key::Added) => {
            "Добавлено файлов: {files}, каталогов: {dirs}, symlink: {symlinks}; новых чанков: {new} из {total}, записано {size}"
        }
        (Locale::En, Key::Deltas) => {
            "Deltas: {created} new, {reused} reused, {size} stored"
        }
        (Locale::Ru, Key::Deltas) => {
            "Дельты: создано {created}, переиспользовано {reused}, записано {size}"
        }
        (Locale::En, Key::Skipped) => "Skipped {count} path(s) inside .volt",
        (Locale::Ru, Key::Skipped) => "Пропущено путей внутри .volt: {count}",
        (Locale::En, Key::Ignored) => "Ignored {count} path(s) matched by .voltignore",
        (Locale::Ru, Key::Ignored) => "Пропущено путей по .voltignore: {count}",
        (Locale::En, Key::LsHeader) => "MODE      SIZE  KIND     ID       PATH",
        (Locale::Ru, Key::LsHeader) => "РЕЖИМ     РАЗМЕР  ТИП      ID       ПУТЬ",
        (Locale::En, Key::HashInfo) => "{id}  {chunks} chunk(s)  {size}",
        (Locale::Ru, Key::HashInfo) => "{id}  чанков: {chunks}  размер: {size}",
        (Locale::En, Key::Repaired) => "Repaired {count} missing or corrupt chunk(s)",
        (Locale::Ru, Key::Repaired) => {
            "Восстановлено отсутствующих или повреждённых чанков: {count}"
        }
        (Locale::En, Key::DoctorChecked) => {
            "Checked {checked} chunk(s): {missing} missing, {corrupt} corrupt"
        }
        (Locale::Ru, Key::DoctorChecked) => {
            "Проверено чанков: {checked}; отсутствуют: {missing}; повреждены: {corrupt}"
        }
        (Locale::En, Key::DoctorHealthy) => "Repository looks healthy.",
        (Locale::Ru, Key::DoctorHealthy) => "Репозиторий в порядке.",
        (Locale::En, Key::DoctorFailed) => "{missing} missing and {corrupt} corrupt chunk(s)",
        (Locale::Ru, Key::DoctorFailed) => {
            "отсутствующих чанков: {missing}; повреждённых: {corrupt}"
        }
        (Locale::En, Key::BundleCreated) => {
            "Bundle written: {entries} entry/entries, {bytes}; merge state excluded"
        }
        (Locale::Ru, Key::BundleCreated) => {
            "Bundle записан: записей {entries}, {bytes}; состояние слияния исключено"
        }
        (Locale::En, Key::BundleVerified) => {
            "Bundle OK: {entries} entry/entries, {bytes}"
        }
        (Locale::Ru, Key::BundleVerified) => {
            "Bundle в порядке: записей {entries}, {bytes}"
        }
        (Locale::En, Key::BundleImported) => {
            "Imported {entries} entry/entries, {bytes} into {path}; run `volt restore HEAD --force` to materialize files"
        }
        (Locale::Ru, Key::BundleImported) => {
            "Импортировано записей: {entries}, {bytes} в {path}; выполните `volt restore HEAD --force`, чтобы восстановить файлы"
        }
        (Locale::En, Key::BundleSkipped) => {
            "Skipped {skipped} object(s) already present in the base chain."
        }
        (Locale::Ru, Key::BundleSkipped) => {
            "Пропущено объектов, уже есть в базовой цепочке: {skipped}."
        }
        (Locale::En, Key::BundleChain) => "Verified chain of {links} bundle(s).",
        (Locale::Ru, Key::BundleChain) => "Проверена цепочка из {links} bundle-файлов.",
        (Locale::En, Key::BundleEncrypted) => {
            "Encrypted with Argon2id + ChaCha20-Poly1305 (passphrase from env)."
        }
        (Locale::Ru, Key::BundleEncrypted) => {
            "Зашифровано Argon2id + ChaCha20-Poly1305 (пароль из окружения)."
        }
        (Locale::En, Key::BundlePushed) => "Pushed {bytes} to {url} over HTTP(S).",
        (Locale::Ru, Key::BundlePushed) => "Отправлено {bytes} по HTTP(S): {url}.",
        (Locale::En, Key::BundlePulled) => "Pulled {bytes} from {url} into a staging file.",
        (Locale::Ru, Key::BundlePulled) => "Получено {bytes} из {url} во временный файл.",
        (Locale::En, Key::NetworkError) => "network transfer failed: {message}",
        (Locale::Ru, Key::NetworkError) => "ошибка сетевой передачи: {message}",
        (Locale::En, Key::HintNetwork) => {
            "Check the URL and set the token env variable (--token-env) if needed."
        }
        (Locale::Ru, Key::HintNetwork) => {
            "Проверьте URL и при необходимости задайте переменную токена (--token-env)."
        }
        (Locale::En, Key::RegistryAdded) => {
            "Registered '{name}' with {links} bundle link(s) at {path}."
        }
        (Locale::Ru, Key::RegistryAdded) => {
            "Зарегистрировано '{name}': звеньев {links}, реестр {path}."
        }
        (Locale::En, Key::RegistryEntryLine) => {
            "{name}: {manifest}, {links} link(s), {bytes}, added {created}, available {available}."
        }
        (Locale::Ru, Key::RegistryEntryLine) => {
            "{name}: {manifest}, звеньев {links}, {bytes}, добавлено {created}, доступен {available}."
        }
        (Locale::En, Key::RegistryPicked) => "Picked '{name}': {manifest}, {bytes}, {links} link(s).",
        (Locale::Ru, Key::RegistryPicked) => {
            "Выбрано '{name}': {manifest}, {bytes}, звеньев {links}."
        }
        (Locale::En, Key::RegistryImported) => "Imported registry entry '{name}' into {path}.",
        (Locale::Ru, Key::RegistryImported) => {
            "Импортирована запись реестра '{name}' в {path}."
        }
        (Locale::En, Key::RegistryNoMatch) => "No available bundle in the registry matches the request.",
        (Locale::Ru, Key::RegistryNoMatch) => {
            "В реестре нет доступного bundle, подходящего под запрос."
        }
        (Locale::En, Key::RegistryError) => "bundle registry error: {message}",
        (Locale::Ru, Key::RegistryError) => "ошибка реестра bundle: {message}",
        (Locale::En, Key::HintRegistry) => {
            "Run `volt bundle registry add <FILE|URL> [--base <SOURCE>...]` first."
        }
        (Locale::Ru, Key::HintRegistry) => {
            "Сначала выполните `volt bundle registry add <FILE|URL> [--base <SOURCE>...]`."
        }
        (Locale::En, Key::Packed) => {
            "Packed {chunks} chunk(s) into {packs} pack(s), {bytes} written; removed {removed} loose file(s)"
        }
        (Locale::Ru, Key::Packed) => {
            "Упаковано чанков: {chunks} в пакетов: {packs}, записано {bytes}; удалено рыхлых файлов: {removed}"
        }
        (Locale::En, Key::NoLoose) => "Nothing to pack.",
        (Locale::Ru, Key::NoLoose) => "Упаковывать нечего.",
        (Locale::En, Key::Committed) => "Committed {id} — {entries} path(s): {message}",
        (Locale::Ru, Key::Committed) => {
            "Создан коммит {id}: путей {entries}, сообщение: {message}"
        }
        (Locale::En, Key::IndexRemoved) => {
            "Removed {count} path(s) from the index (no longer in the worktree)"
        }
        (Locale::Ru, Key::IndexRemoved) => {
            "Удалено из индекса путей: {count} (в рабочем дереве их больше нет)"
        }
        (Locale::En, Key::MergeFastForward) => {
            "Fast-forwarded to {source} at {id}; restored {restored} path(s), removed {removed}"
        }
        (Locale::Ru, Key::MergeFastForward) => {
            "Быстрая перемотка на {source} ({id}); восстановлено путей: {restored}, удалено: {removed}"
        }
        (Locale::En, Key::MergeUpToDate) => "Already up to date at {id}",
        (Locale::Ru, Key::MergeUpToDate) => "Уже актуально: {id}",
        (Locale::En, Key::MergeClean) => {
            "Merge commit {id} with {parents} parent(s), {entries} path(s): {message}"
        }
        (Locale::Ru, Key::MergeClean) => {
            "Коммит слияния {id}: родителей {parents}, путей {entries}, сообщение: {message}"
        }
        (Locale::En, Key::MergeConflicts) => {
            "Merge stopped with {count} conflict(s) against {source}:"
        }
        (Locale::Ru, Key::MergeConflicts) => {
            "Слияние остановлено: конфликтов с {source}: {count}"
        }
        (Locale::En, Key::MergeAborted) => {
            "Merge aborted; restored {restored} path(s), removed {removed}"
        }
        (Locale::Ru, Key::MergeAborted) => {
            "Слияние отменено; восстановлено путей: {restored}, удалено: {removed}"
        }
        (Locale::En, Key::MergeConflictLine) => "{path}  {reasons}",
        (Locale::Ru, Key::MergeConflictLine) => "{path}  {reasons}",
        (Locale::En, Key::ConflictResolved) => "Resolved {count} conflict(s) by staging",
        (Locale::Ru, Key::ConflictResolved) => "Разрешено конфликтов при добавлении: {count}",
        (Locale::En, Key::ConflictSideOurs) => "ours",
        (Locale::Ru, Key::ConflictSideOurs) => "наша сторона",
        (Locale::En, Key::ConflictSideTheirs) => "theirs",
        (Locale::Ru, Key::ConflictSideTheirs) => "их сторона",
        (Locale::En, Key::ResolveResolved) => {
            "Resolved {count} conflict(s) taking {side}; removed {removed} path(s)"
        }
        (Locale::Ru, Key::ResolveResolved) => {
            "Разрешено конфликтов: {count}; выбрана сторона: {side}; удалено путей: {removed}"
        }
        (Locale::En, Key::StagesWritten) => {
            "Wrote {count} merge stage file(s) to .volt/conflicts"
        }
        (Locale::Ru, Key::StagesWritten) => {
            "Записано файлов стадий слияния: {count} в .volt/conflicts"
        }
        (Locale::En, Key::ConflictsHeading) => "Unmerged paths:",
        (Locale::Ru, Key::ConflictsHeading) => "Неслитые пути:",
        (Locale::En, Key::ConflictsNone) => "No unresolved conflicts.",
        (Locale::Ru, Key::ConflictsNone) => "Неразрешённых конфликтов нет.",
        (Locale::En, Key::ConflictKind) => "type",
        (Locale::Ru, Key::ConflictKind) => "тип",
        (Locale::En, Key::ConflictContent) => "content",
        (Locale::Ru, Key::ConflictContent) => "содержимое",
        (Locale::En, Key::ConflictMode) => "mode",
        (Locale::Ru, Key::ConflictMode) => "режим",
        (Locale::En, Key::ConflictUid) => "uid",
        (Locale::Ru, Key::ConflictUid) => "uid",
        (Locale::En, Key::ConflictGid) => "gid",
        (Locale::Ru, Key::ConflictGid) => "gid",
        (Locale::En, Key::ConflictMtime) => "mtime",
        (Locale::Ru, Key::ConflictMtime) => "mtime",
        (Locale::En, Key::ConflictSymlinkTarget) => "symlink target",
        (Locale::Ru, Key::ConflictSymlinkTarget) => "цель symlink",
        (Locale::En, Key::ConflictXattrs) => "xattrs",
        (Locale::Ru, Key::ConflictXattrs) => "xattrs",
        (Locale::En, Key::ConflictDeleteModify) => "deleted/modified",
        (Locale::Ru, Key::ConflictDeleteModify) => "удалён/изменён",
        (Locale::En, Key::ConflictAddAdd) => "both added",
        (Locale::Ru, Key::ConflictAddAdd) => "добавлено обеими сторонами",
        (Locale::En, Key::StatusStaged) => "Changes to be committed:",
        (Locale::Ru, Key::StatusStaged) => "Изменения для коммита:",
        (Locale::En, Key::StatusUnstaged) => "Changes not staged:",
        (Locale::Ru, Key::StatusUnstaged) => "Изменения не в индексе:",
        (Locale::En, Key::StatusUntracked) => "Untracked:",
        (Locale::Ru, Key::StatusUntracked) => "Не отслеживаются:",
        (Locale::En, Key::StatusClean) => "Working tree clean.",
        (Locale::Ru, Key::StatusClean) => "Рабочее дерево чисто.",
        (Locale::En, Key::DiffNoChanges) => "No differences.",
        (Locale::Ru, Key::DiffNoChanges) => "Различий нет.",
        (Locale::En, Key::NoCommits) => "No commits yet.",
        (Locale::Ru, Key::NoCommits) => "Коммитов ещё нет.",
        (Locale::En, Key::LogLine) => "{id}  {date}  {author}  {message}",
        (Locale::Ru, Key::LogLine) => "{id}  {date}  {author}  {message}",
        (Locale::En, Key::ChangeLine) => "{kind}  {path}  {detail}",
        (Locale::Ru, Key::ChangeLine) => "{kind}  {path}  {detail}",
        (Locale::En, Key::ChangeAdded) => "added",
        (Locale::Ru, Key::ChangeAdded) => "добавлен",
        (Locale::En, Key::ChangeDeleted) => "deleted",
        (Locale::Ru, Key::ChangeDeleted) => "удалён",
        (Locale::En, Key::ChangeContent) => "content",
        (Locale::Ru, Key::ChangeContent) => "содержимое",
        (Locale::En, Key::ChangeMetadata) => "metadata",
        (Locale::Ru, Key::ChangeMetadata) => "метаданные",
        (Locale::En, Key::ChangeType) => "type",
        (Locale::Ru, Key::ChangeType) => "тип",
        (Locale::En, Key::DetailAdded) => "new {id}",
        (Locale::Ru, Key::DetailAdded) => "новый {id}",
        (Locale::En, Key::DetailDeleted) => "was {id}",
        (Locale::Ru, Key::DetailDeleted) => "был {id}",
        (Locale::En, Key::DetailContent) => "{old} -> {new}",
        (Locale::Ru, Key::DetailContent) => "{old} -> {new}",
        (Locale::En, Key::DetailMetadata) => "{old} -> {new}",
        (Locale::Ru, Key::DetailMetadata) => "{old} -> {new}",
        (Locale::En, Key::DetailXattrs) => "xattrs changed",
        (Locale::Ru, Key::DetailXattrs) => "xattrs изменены",
        (Locale::En, Key::DetailOwnership) => "uid/gid changed",
        (Locale::Ru, Key::DetailOwnership) => "uid/gid изменены",
        (Locale::En, Key::DetailMtime) => "mtime changed",
        (Locale::Ru, Key::DetailMtime) => "mtime изменён",
        (Locale::En, Key::DetailType) => "{old} -> {new}",
        (Locale::Ru, Key::DetailType) => "{old} -> {new}",
        (Locale::En, Key::BranchCreated) => "Created branch {name} at {id}",
        (Locale::Ru, Key::BranchCreated) => "Создана ветка {name} на коммите {id}",
        (Locale::En, Key::BranchDeleted) => "Deleted branch {name}",
        (Locale::Ru, Key::BranchDeleted) => "Удалена ветка {name}",
        (Locale::En, Key::BranchListLine) => "{marker} {name}  {id}",
        (Locale::Ru, Key::BranchListLine) => "{marker} {name}  {id}",
        (Locale::En, Key::TagCreated) => "Created {kind} tag {name} at {id}",
        (Locale::Ru, Key::TagCreated) => "Создан {kind} тег {name} на коммите {id}",
        (Locale::En, Key::TagDeleted) => "Deleted tag {name}",
        (Locale::Ru, Key::TagDeleted) => "Удалён тег {name}",
        (Locale::En, Key::TagListLine) => "{name}  {id}  {kind}{detail}",
        (Locale::Ru, Key::TagListLine) => "{name}  {id}  {kind}{detail}",
        (Locale::En, Key::TagAnnotated) => "annotated",
        (Locale::Ru, Key::TagAnnotated) => "annotated",
        (Locale::En, Key::TagLightweight) => "lightweight",
        (Locale::Ru, Key::TagLightweight) => "lightweight",
        (Locale::En, Key::NoTags) => "No tags.",
        (Locale::Ru, Key::NoTags) => "Тегов нет.",
        (Locale::En, Key::CheckedOut) => {
            "Switched to {name} at {id}; restored {restored} path(s), removed {removed}"
        }
        (Locale::Ru, Key::CheckedOut) => {
            "Переключено на {name} ({id}); восстановлено путей: {restored}, удалено: {removed}"
        }
        (Locale::En, Key::Restored) => {
            "Restored {restored} path(s) from {source}; removed {removed}"
        }
        (Locale::Ru, Key::Restored) => {
            "Восстановлено путей из {source}: {restored}; удалено: {removed}"
        }
        (Locale::En, Key::MetadataSkipped) => {
            "Metadata not fully restored for {count} path(s) (uid/gid, mtime or xattrs)"
        }
        (Locale::Ru, Key::MetadataSkipped) => {
            "Метаданные восстановлены не полностью для путей: {count} (uid/gid, mtime или xattrs)"
        }
        (Locale::En, Key::NotARepo) => "not a Volt repository (no .volt found from {path})",
        (Locale::Ru, Key::NotARepo) => "не репозиторий Volt (.volt не найден, поиск от {path})",
        (Locale::En, Key::AlreadyExists) => "a Volt repository already exists at {path}",
        (Locale::Ru, Key::AlreadyExists) => "репозиторий Volt уже существует: {path}",
        (Locale::En, Key::DestinationNotEmpty) => "destination {path} is not empty",
        (Locale::Ru, Key::DestinationNotEmpty) => "каталог назначения не пуст: {path}",
        (Locale::En, Key::OutsideRepo) => "path {path} is outside the repository worktree",
        (Locale::Ru, Key::OutsideRepo) => "путь {path} вне рабочего дерева репозитория",
        (Locale::En, Key::UnsupportedKind) => {
            "unsupported path {path}: expected a file, directory or symlink"
        }
        (Locale::Ru, Key::UnsupportedKind) => {
            "неподдерживаемый путь {path}: ожидаются файл, каталог или symlink"
        }
        (Locale::En, Key::Config) => "invalid repository configuration: {message}",
        (Locale::Ru, Key::Config) => "некорректная конфигурация репозитория: {message}",
        (Locale::En, Key::Delta) => "delta codec error: {message}",
        (Locale::Ru, Key::Delta) => "ошибка VCDIFF-декодера: {message}",
        (Locale::En, Key::Walk) => "directory walk error: {message}",
        (Locale::Ru, Key::Walk) => "ошибка обхода каталога: {message}",
        (Locale::En, Key::Io) => "I/O error: {message}",
        (Locale::Ru, Key::Io) => "ошибка ввода/вывода: {message}",
        (Locale::En, Key::Sqlite) => "database error: {message}",
        (Locale::Ru, Key::Sqlite) => "ошибка базы данных: {message}",
        (Locale::En, Key::Toml) => "configuration parse error: {message}",
        (Locale::Ru, Key::Toml) => "ошибка разбора конфигурации: {message}",
        (Locale::En, Key::Integrity) => "repository integrity check failed: {message}",
        (Locale::Ru, Key::Integrity) => "проверка целостности не пройдена: {message}",
        (Locale::En, Key::EmptyCommit) => "nothing to commit: no staged changes",
        (Locale::Ru, Key::EmptyCommit) => "нечего коммитить: нет изменений в индексе",
        (Locale::En, Key::InvalidPath) => {
            "invalid path {path}: expected a relative path inside the worktree"
        }
        (Locale::Ru, Key::InvalidPath) => {
            "некорректный путь {path}: нужен относительный путь внутри рабочего дерева"
        }
        (Locale::En, Key::InvalidRef) => "invalid ref name {name}",
        (Locale::Ru, Key::InvalidRef) => "некорректное имя ref: {name}",
        (Locale::En, Key::BranchExists) => "branch {name} already exists",
        (Locale::Ru, Key::BranchExists) => "ветка {name} уже существует",
        (Locale::En, Key::BranchNotFound) => "branch {name} not found",
        (Locale::Ru, Key::BranchNotFound) => "ветка {name} не найдена",
        (Locale::En, Key::CurrentBranch) => "cannot delete branch {name}: it is checked out",
        (Locale::Ru, Key::CurrentBranch) => {
            "нельзя удалить ветку {name}: она текущая"
        }
        (Locale::En, Key::DirtyWorktree) => {
            "local changes would be overwritten; pass --force to discard them"
        }
        (Locale::Ru, Key::DirtyWorktree) => {
            "локальные изменения будут перезаписаны; используйте --force, чтобы отбросить их"
        }
        (Locale::En, Key::Xattr) => "extended attribute error: {message}",
        (Locale::Ru, Key::Xattr) => "ошибка расширенных атрибутов: {message}",
        (Locale::En, Key::CommitNotFound) => "commit {id} not found",
        (Locale::Ru, Key::CommitNotFound) => "коммит {id} не найден",
        (Locale::En, Key::PathNotInCommit) => "path {path} is not in the target commit",
        (Locale::Ru, Key::PathNotInCommit) => "путь {path} отсутствует в целевом коммите",
        (Locale::En, Key::MergeInProgress) => {
            "a merge is already in progress; continue or abort it first"
        }
        (Locale::Ru, Key::MergeInProgress) => {
            "слитие уже начато: сначала продолжите или отмените его"
        }
        (Locale::En, Key::NoMergeInProgress) => "no merge in progress",
        (Locale::Ru, Key::NoMergeInProgress) => "слитие не начато",
        (Locale::En, Key::NoMergeBase) => {
            "no common ancestor between HEAD and {name}; unrelated histories are not merged in v1"
        }
        (Locale::Ru, Key::NoMergeBase) => {
            "нет общего предка между HEAD и {name}; в v1 несвязанные истории не сливаются"
        }
        (Locale::En, Key::UnresolvedConflicts) => {
            "{count} unresolved conflict(s); resolve them and run `volt merge --continue`"
        }
        (Locale::Ru, Key::UnresolvedConflicts) => {
            "неразрешённых конфликтов: {count}; разрешите их и выполните `volt merge --continue`"
        }
        (Locale::En, Key::ResolveSide) => "choose exactly one of --ours or --theirs",
        (Locale::Ru, Key::ResolveSide) => {
            "нужно выбрать ровно одну сторону: --ours или --theirs"
        }
        (Locale::En, Key::PathNotConflicted) => {
            "path {path} is not conflicted in the current merge"
        }
        (Locale::Ru, Key::PathNotConflicted) => {
            "путь {path} не конфликтует в текущем слиянии"
        }
        (Locale::En, Key::Bundle) => "invalid or damaged bundle: {message}",
        (Locale::Ru, Key::Bundle) => {
            "некорректный или повреждённый bundle: {message}"
        }
        (Locale::En, Key::Chunker) => "chunker error: {message}",
        (Locale::Ru, Key::Chunker) => "ошибка чанкера: {message}",
        (Locale::En, Key::Pipeline) => "pipeline error: {message}",
        (Locale::Ru, Key::Pipeline) => "ошибка конвейера: {message}",
        (Locale::En, Key::HintInit) => "Run `volt init <path>` first.",
        (Locale::Ru, Key::HintInit) => "Сначала выполните `volt init <path>`.",
        (Locale::En, Key::HintExists) => {
            "Use the existing repository or choose another path."
        }
        (Locale::Ru, Key::HintExists) => {
            "Используйте существующий репозиторий или выберите другой путь."
        }
        (Locale::En, Key::HintDestinationNotEmpty) => {
            "Choose an empty directory, or remove unrelated files before importing."
        }
        (Locale::Ru, Key::HintDestinationNotEmpty) => {
            "Выберите пустую директорию или удалите посторонние файлы перед импортом."
        }
        (Locale::En, Key::HintUnsupported) => {
            "Only regular files, directories and symlinks are supported in v1."
        }
        (Locale::Ru, Key::HintUnsupported) => {
            "В v1 поддерживаются только файлы, каталоги и symlink."
        }
        (Locale::En, Key::HintConfig) => {
            "Edit .volt/config.toml or delete it to regenerate defaults."
        }
        (Locale::Ru, Key::HintConfig) => {
            "Измените .volt/config.toml или удалите его для создания конфигурации по умолчанию."
        }
        (Locale::En, Key::HintDelta) => {
            "The delta is only a cache; rebuild it with a fresh `volt add`."
        }
        (Locale::Ru, Key::HintDelta) => {
            "Дельта — только кэш; пересоздайте её повторным `volt add`."
        }
        (Locale::En, Key::HintStage) => {
            "Run `volt add <path>` (or `volt add --all`) first."
        }
        (Locale::Ru, Key::HintStage) => {
            "Сначала выполните `volt add <path>` (или `volt add --all`)."
        }
        (Locale::En, Key::HintDirty) => {
            "Commit or restore your changes, or pass --force to discard them."
        }
        (Locale::Ru, Key::HintDirty) => {
            "Закоммитьте или восстановите изменения, либо используйте --force."
        }
        (Locale::En, Key::HintBranch) => "Run `volt branch <name>` to create one.",
        (Locale::Ru, Key::HintBranch) => "Создайте её командой `volt branch <name>`.",
        (Locale::En, Key::HintCommit) => "Run `volt add --all && volt commit -m \"...\"` first.",
        (Locale::Ru, Key::HintCommit) => {
            "Сначала выполните `volt add --all && volt commit -m \"...\"`."
        }
        (Locale::En, Key::HintXattr) => {
            "Check filesystem support and permissions for extended attributes."
        }
        (Locale::Ru, Key::HintXattr) => {
            "Проверьте поддержку и права на расширенные атрибуты в файловой системе."
        }
        (Locale::En, Key::HintMergeInProgress) => {
            "Run `volt merge --continue` or `volt merge --abort`."
        }
        (Locale::Ru, Key::HintMergeInProgress) => {
            "Выполните `volt merge --continue` или `volt merge --abort`."
        }
        (Locale::En, Key::HintUnresolved) => {
            "Edit the listed paths, run `volt add <path>`, then `volt merge --continue`."
        }
        (Locale::Ru, Key::HintUnresolved) => {
            "Измените перечисленные пути, выполните `volt add <path>`, затем `volt merge --continue`."
        }
        (Locale::En, Key::HintNoMergeBase) => {
            "Use `volt checkout` or `volt restore` to work with unrelated histories."
        }
        (Locale::Ru, Key::HintNoMergeBase) => {
            "Для несвязанных историй используйте `volt checkout` или `volt restore`."
        }
        (Locale::En, Key::HintResolveSide) => {
            "Use `volt resolve --ours <path>` or `volt resolve --theirs <path>`."
        }
        (Locale::Ru, Key::HintResolveSide) => {
            "Используйте `volt resolve --ours <путь>` или `volt resolve --theirs <путь>`."
        }
        (Locale::En, Key::HintPathNotConflicted) => {
            "Run `volt conflicts` to list conflicted paths."
        }
        (Locale::Ru, Key::HintPathNotConflicted) => {
            "Выполните `volt conflicts`, чтобы увидеть конфликтные пути."
        }
        (Locale::En, Key::HintBundle) => {
            "Run `volt bundle verify <file> [--base <FILE>...] [--passphrase-env VAR]` to locate the damage, or recreate the chain."
        }
        (Locale::Ru, Key::HintBundle) => {
            "Выполните `volt bundle verify <file> [--base <FILE>...] [--passphrase-env VAR]`, чтобы найти повреждение, или создайте цепочку заново."
        }
        (Locale::En, Key::GitExported) => {
            "Exported {commits} commit(s) to Git at {path} on {branch} ({sha})."
        }
        (Locale::Ru, Key::GitExported) => {
            "Экспортировано коммитов: {commits} в Git {path}, ветка {branch} ({sha})."
        }
        (Locale::En, Key::GitImported) => {
            "Imported {commits} commit(s) from Git {sha} into a new Volt repository at {path}."
        }
        (Locale::Ru, Key::GitImported) => {
            "Импортировано коммитов: {commits} из Git {sha} в новый репозиторий Volt {path}."
        }
        (Locale::En, Key::GitCloned) => {
            "Cloned {commits} commit(s) over the Git protocol; Volt repository at {path} ({sha})."
        }
        (Locale::Ru, Key::GitCloned) => {
            "Клонировано коммитов по протоколу Git: {commits}; репозиторий Volt {path} ({sha})."
        }
        (Locale::En, Key::GitTags) => "Tags: {tags}.",
        (Locale::Ru, Key::GitTags) => "Тегов: {tags}.",
        (Locale::En, Key::GitPushed) => {
            "Pushed {commits} commit(s) to {url} on {branch} ({sha})."
        }
        (Locale::Ru, Key::GitPushed) => {
            "Отправлено коммитов: {commits} в {url}, ветка {branch} ({sha})."
        }
        (Locale::En, Key::GitLossy) => {
            "Git bridge is lossy: uid/gid, mtime, xattrs and Windows attributes are not preserved."
        }
        (Locale::Ru, Key::GitLossy) => {
            "Мост Git теряет данные: uid/gid, mtime, xattrs и атрибуты Windows не сохраняются."
        }
        (Locale::En, Key::GitMetadata) => {
            "Bridge metadata preserved through refs/notes/volt: mode, uid/gid, mtime, xattrs and Windows attributes."
        }
        (Locale::Ru, Key::GitMetadata) => {
            "Метаданные моста сохранены через refs/notes/volt: mode, uid/gid, mtime, xattrs и атрибуты Windows."
        }
        (Locale::En, Key::GitRemoteSnapshot) => {
            "GitHub fetch is snapshot-only: the Volt commit has no Git parents."
        }
        (Locale::Ru, Key::GitRemoteSnapshot) => {
            "Загрузка из GitHub создаёт только snapshot: у Volt-коммита нет родителей из Git."
        }
        (Locale::En, Key::GitError) => "Git bridge error: {message}",
        (Locale::Ru, Key::GitError) => "ошибка моста Git: {message}",
        (Locale::En, Key::HintGit) => {
            "Run `volt git clone <URL> <DEST>` for full Git history, `volt git push <URL>` from a Volt repo, or `volt git export <DEST>` / `volt git import <SOURCE> <DEST>` for local bridges. `volt git fetch <URL> <DEST>` stays snapshot-only."
        }
        (Locale::Ru, Key::HintGit) => {
            "Для полной истории Git используйте `volt git clone <URL> <DEST>`, для публикации — `volt git push <URL>` из репозитория Volt. Локальный мост: `volt git export <DEST>` и `volt git import <SOURCE> <DEST>`. `volt git fetch <URL> <DEST>` остаётся snapshot-загрузкой."
        }
        (Locale::En, Key::ConfigShown) => "Global config: {path}",
        (Locale::Ru, Key::ConfigShown) => "Глобальный конфиг: {path}",
        (Locale::En, Key::ConfigCreated) => "Created global config: {path}",
        (Locale::Ru, Key::ConfigCreated) => "Создан глобальный конфиг: {path}",
        (Locale::En, Key::ConfigSet) => "Set {key} = {value} in {path}",
        (Locale::Ru, Key::ConfigSet) => "Установлено {key} = {value} в {path}",
        (Locale::En, Key::ConfigInvalid) => "invalid global config: {message}",
        (Locale::Ru, Key::ConfigInvalid) => "некорректный глобальный конфиг: {message}",
        (Locale::En, Key::ProgressAdd) => "Reading and chunking files",
        (Locale::Ru, Key::ProgressAdd) => "Чтение и чанкование файлов",
        (Locale::En, Key::ProgressCommit) => "Freezing index",
        (Locale::Ru, Key::ProgressCommit) => "Фиксация индекса",
        (Locale::En, Key::ProgressGitExport) => "Exporting Volt history to Git",
        (Locale::Ru, Key::ProgressGitExport) => "Экспорт истории Volt в Git",
        (Locale::En, Key::ProgressGitImport) => "Importing Git history",
        (Locale::Ru, Key::ProgressGitImport) => "Импорт истории Git",
        (Locale::En, Key::ProgressGitPush) => "Pushing Git history",
        (Locale::Ru, Key::ProgressGitPush) => "Отправка истории Git",
        (Locale::En, Key::ProgressDoctor) => "Checking stored chunks",
        (Locale::Ru, Key::ProgressDoctor) => "Проверка чанков",
        (Locale::En, Key::ProgressGc) => "Packing loose chunks",
        (Locale::Ru, Key::ProgressGc) => "Упаковка чанков",
        (Locale::En, Key::ProgressBundle) => "Writing bundle",
        (Locale::Ru, Key::ProgressBundle) => "Запись bundle",
        (Locale::En, Key::Done) => "done",
        (Locale::Ru, Key::Done) => "готово",
    }
}

/// Render a template, replacing `{name}` with values from `vars`.
pub fn t(locale: Locale, key: Key, vars: &Vars) -> String {
    let mut text = template(locale, key).to_string();
    for (name, value) in &vars.0 {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

pub fn format_error(error: &Error, locale: Locale) -> String {
    match error {
        Error::NotARepo(path) => t(
            locale,
            Key::NotARepo,
            &Vars::new().set("path", path.display()),
        ),
        Error::AlreadyExists(path) => t(
            locale,
            Key::AlreadyExists,
            &Vars::new().set("path", path.display()),
        ),
        Error::DestinationNotEmpty(path) => t(
            locale,
            Key::DestinationNotEmpty,
            &Vars::new().set("path", path.display()),
        ),
        Error::OutsideRepo(path) => t(
            locale,
            Key::OutsideRepo,
            &Vars::new().set("path", path.display()),
        ),
        Error::UnsupportedKind(path) => t(
            locale,
            Key::UnsupportedKind,
            &Vars::new().set("path", path.display()),
        ),
        Error::Config(message) => t(locale, Key::Config, &Vars::new().set("message", message)),
        Error::Delta(message) => t(locale, Key::Delta, &Vars::new().set("message", message)),
        Error::Walk(message) => t(locale, Key::Walk, &Vars::new().set("message", message)),
        Error::Io(error) => t(locale, Key::Io, &Vars::new().set("message", error)),
        Error::Sqlite(error) => t(locale, Key::Sqlite, &Vars::new().set("message", error)),
        Error::Toml(error) => t(locale, Key::Toml, &Vars::new().set("message", error)),
        Error::Integrity(message) => {
            t(locale, Key::Integrity, &Vars::new().set("message", message))
        }
        Error::EmptyCommit => t(locale, Key::EmptyCommit, &Vars::new()),
        Error::NoCommits => t(locale, Key::NoCommits, &Vars::new()),
        Error::InvalidPath(path) => t(locale, Key::InvalidPath, &Vars::new().set("path", path)),
        Error::InvalidRef(name) => t(locale, Key::InvalidRef, &Vars::new().set("name", name)),
        Error::BranchExists(name) => t(locale, Key::BranchExists, &Vars::new().set("name", name)),
        Error::BranchNotFound(name) => {
            t(locale, Key::BranchNotFound, &Vars::new().set("name", name))
        }
        Error::CurrentBranch(name) => t(locale, Key::CurrentBranch, &Vars::new().set("name", name)),
        Error::DirtyWorktree => t(locale, Key::DirtyWorktree, &Vars::new()),
        Error::Xattr(message) => t(locale, Key::Xattr, &Vars::new().set("message", message)),
        Error::CommitNotFound(id) => t(locale, Key::CommitNotFound, &Vars::new().set("id", id)),
        Error::PathNotInCommit(path) => {
            t(locale, Key::PathNotInCommit, &Vars::new().set("path", path))
        }
        Error::MergeInProgress => t(locale, Key::MergeInProgress, &Vars::new()),
        Error::NoMergeInProgress => t(locale, Key::NoMergeInProgress, &Vars::new()),
        Error::NoMergeBase(name) => t(locale, Key::NoMergeBase, &Vars::new().set("name", name)),
        Error::UnresolvedConflicts(count) => t(
            locale,
            Key::UnresolvedConflicts,
            &Vars::new().set("count", count),
        ),
        Error::ResolveSide => t(locale, Key::ResolveSide, &Vars::new()),
        Error::PathNotConflicted(path) => t(
            locale,
            Key::PathNotConflicted,
            &Vars::new().set("path", path),
        ),
        Error::Bundle(message) => t(locale, Key::Bundle, &Vars::new().set("message", message)),
        Error::Network(message) => t(
            locale,
            Key::NetworkError,
            &Vars::new().set("message", message),
        ),
        Error::Registry(message) => t(
            locale,
            Key::RegistryError,
            &Vars::new().set("message", message),
        ),
        Error::Git(message) => t(locale, Key::GitError, &Vars::new().set("message", message)),
        Error::Chunker(message) => t(locale, Key::Chunker, &Vars::new().set("message", message)),
        Error::Pipeline(message) => t(locale, Key::Pipeline, &Vars::new().set("message", message)),
    }
}

pub fn format_hint(error: &Error, locale: Locale) -> Option<String> {
    let key = match error {
        Error::NotARepo(_) => Key::HintInit,
        Error::AlreadyExists(_) => Key::HintExists,
        Error::DestinationNotEmpty(_) => Key::HintDestinationNotEmpty,
        Error::UnsupportedKind(_) => Key::HintUnsupported,
        Error::Config(_) => Key::HintConfig,
        Error::Delta(_) => Key::HintDelta,
        Error::EmptyCommit => Key::HintStage,
        Error::DirtyWorktree => Key::HintDirty,
        Error::BranchNotFound(_) => Key::HintBranch,
        Error::NoCommits | Error::CommitNotFound(_) => Key::HintCommit,
        Error::Xattr(_) => Key::HintXattr,
        Error::MergeInProgress => Key::HintMergeInProgress,
        Error::UnresolvedConflicts(_) => Key::HintUnresolved,
        Error::NoMergeBase(_) => Key::HintNoMergeBase,
        Error::ResolveSide => Key::HintResolveSide,
        Error::PathNotConflicted(_) => Key::HintPathNotConflicted,
        Error::Bundle(_) => Key::HintBundle,
        Error::Network(_) => Key::HintNetwork,
        Error::Registry(_) => Key::HintRegistry,
        Error::Git(_) => Key::HintGit,
        _ => return None,
    };
    Some(t(locale, key, &Vars::new()))
}

/// Translate a stable conflict reason token from SQL into the active locale.
pub fn conflict_field(locale: Locale, token: &str) -> String {
    let key = match token {
        "kind" => Key::ConflictKind,
        "content" => Key::ConflictContent,
        "mode" => Key::ConflictMode,
        "uid" => Key::ConflictUid,
        "gid" => Key::ConflictGid,
        "mtime" => Key::ConflictMtime,
        "symlink_target" => Key::ConflictSymlinkTarget,
        "xattrs" => Key::ConflictXattrs,
        "delete_modify" => Key::ConflictDeleteModify,
        "add_add" => Key::ConflictAddAdd,
        _ => return token.to_string(),
    };
    t(locale, key, &Vars::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn both_locales_render_errors() {
        let error = Error::NotARepo(PathBuf::from("/work"));
        assert!(format_error(&error, Locale::En).starts_with("not a Volt repository"));
        assert!(format_error(&error, Locale::Ru).contains("/work"));
        assert!(format_hint(&error, Locale::Ru)
            .unwrap()
            .contains("volt init"));

        let error = Error::ResolveSide;
        assert!(format_error(&error, Locale::En).contains("exactly one"));
        assert!(format_error(&error, Locale::Ru).contains("ровно одну"));
        assert!(format_hint(&error, Locale::Ru)
            .unwrap()
            .contains("resolve --ours"));

        let error = Error::PathNotConflicted("x".to_string());
        assert!(format_error(&error, Locale::En).contains("x"));
        assert!(format_error(&error, Locale::Ru).contains("x"));
    }

    #[test]
    fn unknown_placeholders_are_left_untouched() {
        let rendered = t(Locale::En, Key::NoLoose, &Vars::new().set("unused", "x"));
        assert_eq!(rendered, "Nothing to pack.");
    }
}
