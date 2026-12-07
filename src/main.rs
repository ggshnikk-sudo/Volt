use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use tracing_subscriber::EnvFilter;
use volt::cli::{BundleAction, Cli, Command, ConfigAction, GitAction, RegistryAction};
use volt::config::Config;
use volt::error::{Error, Result};
use volt::git_protocol;
use volt::global_config::GlobalConfig;
use volt::hash::{self, Hash};
use volt::history::{Change, ChangeKind};
use volt::i18n::{self, Key, Locale, Vars};
use volt::output::human_size;
use volt::repo::{
    ApplySummary, Conflict, GitExportSummary, GitImportSummary, MergeOutcome, Repo, ResolveSide,
};
use volt::store::bundle::BundleReport;
use volt::store::registry::{self, ListedEntry, RegistryEntry};
use volt::store::transfer::{self, TransferReport};
use volt::ux;

fn short_id(id: Option<Hash>) -> String {
    id.map(|hash| hash::to_hex(&hash[..8]))
        .unwrap_or_else(|| "--------".to_string())
}

fn change_key(kind: ChangeKind) -> Key {
    match kind {
        ChangeKind::Added => Key::ChangeAdded,
        ChangeKind::Deleted => Key::ChangeDeleted,
        ChangeKind::Content => Key::ChangeContent,
        ChangeKind::Metadata => Key::ChangeMetadata,
        ChangeKind::Type => Key::ChangeType,
    }
}

fn format_change(locale: Locale, change: &Change) -> String {
    let kind = i18n::t(locale, change_key(change.kind), &Vars::new());
    let detail = match change.kind {
        ChangeKind::Added => i18n::t(
            locale,
            Key::DetailAdded,
            &Vars::new().set("id", short_id(change.new_id())),
        ),
        ChangeKind::Deleted => i18n::t(
            locale,
            Key::DetailDeleted,
            &Vars::new().set("id", short_id(change.old_id())),
        ),
        ChangeKind::Content => i18n::t(
            locale,
            Key::DetailContent,
            &Vars::new()
                .set("old", short_id(change.old_id()))
                .set("new", short_id(change.new_id())),
        ),
        ChangeKind::Metadata => {
            let old_entry = change.old.as_ref();
            let new_entry = change.new.as_ref();
            let before = old_entry
                .map(|entry| format!("{:04o}", entry.mode))
                .unwrap_or_else(|| "----".to_string());
            let after = new_entry
                .map(|entry| format!("{:04o}", entry.mode))
                .unwrap_or_else(|| "----".to_string());
            let mut details = Vec::new();
            if before != after {
                details.push(i18n::t(
                    locale,
                    Key::DetailMetadata,
                    &Vars::new().set("old", &before).set("new", &after),
                ));
            }
            if let (Some(old_entry), Some(new_entry)) = (old_entry, new_entry) {
                if old_entry.xattrs != new_entry.xattrs {
                    details.push(i18n::t(locale, Key::DetailXattrs, &Vars::new()));
                }
                if old_entry.uid != new_entry.uid || old_entry.gid != new_entry.gid {
                    details.push(i18n::t(locale, Key::DetailOwnership, &Vars::new()));
                }
                if old_entry.mtime_ns != new_entry.mtime_ns {
                    details.push(i18n::t(locale, Key::DetailMtime, &Vars::new()));
                }
            }
            if details.is_empty() {
                details.push(i18n::t(
                    locale,
                    Key::DetailMetadata,
                    &Vars::new().set("old", &before).set("new", &after),
                ));
            }
            details.join("; ")
        }
        ChangeKind::Type => {
            let before = change
                .old
                .as_ref()
                .map(|entry| entry.kind.as_str())
                .unwrap_or("?");
            let after = change
                .new
                .as_ref()
                .map(|entry| entry.kind.as_str())
                .unwrap_or("?");
            i18n::t(
                locale,
                Key::DetailType,
                &Vars::new().set("old", before).set("new", after),
            )
        }
    };

    i18n::t(
        locale,
        Key::ChangeLine,
        &Vars::new()
            .set("kind", kind)
            .set("path", &change.path)
            .set("detail", detail),
    )
}

fn format_conflict(locale: Locale, conflict: &Conflict) -> String {
    let reasons = conflict
        .reason
        .split(',')
        .map(|token| i18n::conflict_field(locale, token))
        .collect::<Vec<_>>()
        .join(", ");
    i18n::t(
        locale,
        Key::MergeConflictLine,
        &Vars::new()
            .set("path", &conflict.path)
            .set("reasons", reasons),
    )
}

fn print_changes(locale: Locale, heading: Key, changes: &[Change]) {
    if changes.is_empty() {
        return;
    }
    println!("{}", i18n::t(locale, heading, &Vars::new()));
    for change in changes {
        println!("{}", format_change(locale, change));
    }
}

fn print_bundle(locale: Locale, key: Key, report: &BundleReport, path: &std::path::Path) {
    println!(
        "{}",
        i18n::t(
            locale,
            key,
            &Vars::new()
                .set("path", path.display())
                .set("entries", report.entries)
                .set("bytes", human_size(report.bytes))
                .set("skipped", report.skipped)
        )
    );
    if report.skipped > 0 {
        println!(
            "{}",
            i18n::t(
                locale,
                Key::BundleSkipped,
                &Vars::new().set("skipped", report.skipped)
            )
        );
    }
}

fn print_bundle_chain(locale: Locale, links: usize) {
    if links > 1 {
        println!(
            "{}",
            i18n::t(locale, Key::BundleChain, &Vars::new().set("links", links))
        );
    }
}

fn print_bundle_encrypted(locale: Locale) {
    println!("{}", i18n::t(locale, Key::BundleEncrypted, &Vars::new()));
}

fn bundle_passphrase(name: &str) -> Result<Option<String>> {
    match std::env::var(name) {
        Ok(value) if value.is_empty() => Err(volt::error::Error::Bundle(format!(
            "passphrase in {name} is empty"
        ))),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(volt::error::Error::Bundle(format!(
            "passphrase in {name} is not valid Unicode"
        ))),
    }
}

fn bundle_token(name: &str) -> Result<Option<String>> {
    let value = match std::env::var(name) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(volt::error::Error::Network(format!(
                "token in {name} is not valid Unicode"
            )));
        }
    };
    match value {
        Some(value) if value.is_empty() => Err(volt::error::Error::Network(format!(
            "token in {name} is empty"
        ))),
        Some(value) => Ok(Some(value)),
        None => Ok(None),
    }
}

fn print_bundle_transfer(locale: Locale, key: Key, report: &TransferReport, url: &str) {
    println!(
        "{}",
        i18n::t(
            locale,
            key,
            &Vars::new()
                .set("bytes", human_size(report.bytes))
                .set("url", url)
        )
    );
}

fn registry_manifest_filter(value: Option<&str>) -> Result<Option<String>> {
    match value {
        None => Ok(None),
        Some(text) => {
            let hash = hash::from_hex(text)
                .ok_or_else(|| Error::Registry(format!("invalid BLAKE3 manifest {text}")))?;
            Ok(Some(hash::to_hex(&hash)))
        }
    }
}

fn availability_word(locale: Locale, available: bool) -> &'static str {
    match (locale, available) {
        (Locale::En, true) => "yes",
        (Locale::En, false) => "no",
        (Locale::Ru, true) => "да",
        (Locale::Ru, false) => "нет",
    }
}

fn print_registry_entry(locale: Locale, listed: &ListedEntry) {
    let entry = &listed.entry;
    println!(
        "{}",
        i18n::t(
            locale,
            Key::RegistryEntryLine,
            &Vars::new()
                .set("name", &entry.name)
                .set("manifest", entry.manifest().unwrap_or("none"))
                .set("links", entry.links())
                .set("bytes", human_size(entry.total_bytes()))
                .set("created", entry.created_at)
                .set("available", availability_word(locale, listed.available))
        )
    );
}

fn print_registry_pick(locale: Locale, entry: &RegistryEntry) {
    println!(
        "{}",
        i18n::t(
            locale,
            Key::RegistryPicked,
            &Vars::new()
                .set("name", &entry.name)
                .set("manifest", entry.manifest().unwrap_or("none"))
                .set("bytes", human_size(entry.total_bytes()))
                .set("links", entry.links())
        )
    );
}

fn print_git_export(locale: Locale, summary: &GitExportSummary, destination: &Path) {
    println!(
        "{}",
        i18n::t(
            locale,
            Key::GitExported,
            &Vars::new()
                .set("commits", summary.commits)
                .set("path", destination.display())
                .set("branch", &summary.branch)
                .set("sha", volt::git::to_hex(&summary.git_sha))
        )
    );
    let _ = summary.objects;
    let _ = summary.bytes;
    print_git_tags(locale, summary.tags);
}

fn print_git_tags(locale: Locale, tags: usize) {
    if tags > 0 {
        println!(
            "{}",
            i18n::t(locale, Key::GitTags, &Vars::new().set("tags", tags))
        );
    }
}

fn print_git_import(locale: Locale, summary: &GitImportSummary, destination: &Path) {
    println!(
        "{}",
        i18n::t(
            locale,
            Key::GitImported,
            &Vars::new()
                .set("commits", summary.commits)
                .set("sha", volt::git::to_hex(&summary.git_sha))
                .set("path", destination.display())
        )
    );
    let _ = summary.files;
    let _ = summary.symlinks;
    let _ = summary.dirs;
    print_git_tags(locale, summary.tags);
}

fn print_git_cloned(locale: Locale, summary: &GitImportSummary, destination: &Path) {
    println!(
        "{}",
        i18n::t(
            locale,
            Key::GitCloned,
            &Vars::new()
                .set("commits", summary.commits)
                .set("sha", volt::git::to_hex(&summary.git_sha))
                .set("path", destination.display())
        )
    );
    print_git_tags(locale, summary.tags);
}

fn print_git_fidelity(locale: Locale, metadata: bool) {
    let key = if metadata {
        Key::GitMetadata
    } else {
        Key::GitLossy
    };
    println!("{}", i18n::t(locale, key, &Vars::new()));
}

fn clone_git(
    source: &str,
    destination: &Path,
    reference: Option<&str>,
    branch: Option<&str>,
    token_env: &str,
) -> Result<GitImportSummary> {
    let token = bundle_token(token_env)?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".volt-clone-")
        .tempdir_in(parent)?;
    let git_dir = staging.path().join("source.git");
    git_protocol::clone_bare(source, &git_dir, token.as_deref())?;
    Repo::git_import(
        &git_dir,
        destination,
        reference.unwrap_or("HEAD"),
        branch,
        None,
    )
}

fn push_git(
    url: &str,
    source: &str,
    branch: Option<&str>,
    email: Option<&str>,
    force: bool,
    token_env: &str,
) -> Result<GitExportSummary> {
    let mut repo = Repo::discover(Path::new("."))?;
    let tmp = repo.volt_dir.join("tmp");
    fs::create_dir_all(&tmp)?;
    let staging = tempfile::Builder::new()
        .prefix(".volt-push-")
        .tempdir_in(tmp)?;
    let git_dir = staging.path().join("push.git");
    let summary = repo.git_export(&git_dir, source, branch, email)?;
    let token = bundle_token(token_env)?;
    git_protocol::push(&git_dir, url, &summary.branch, token.as_deref(), force)?;
    Ok(summary)
}

fn print_apply(locale: Locale, applied: &ApplySummary) {
    if applied.metadata_skipped > 0 {
        println!(
            "{}",
            i18n::t(
                locale,
                Key::MetadataSkipped,
                &Vars::new().set("count", applied.metadata_skipped)
            )
        );
    }
}

fn parse_bool(value: &str) -> Result<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        other => Err(Error::Config(format!(
            "expected a boolean (true/false), got {other:?}"
        ))),
    }
}

fn apply_global_setting(
    cfg: &mut GlobalConfig,
    key: &str,
    value: &str,
    locale: Locale,
) -> Result<()> {
    match key {
        "locale" => {
            cfg.locale = match value.trim().to_ascii_lowercase().as_str() {
                "en" | "english" => Locale::En,
                "ru" | "russian" | "русский" => Locale::Ru,
                other => {
                    return Err(Error::Config(format!(
                        "unknown locale {other:?}; use en or ru"
                    )));
                }
            };
        }
        "ui.theme" => {
            cfg.ui.theme = value.trim().to_string();
        }
        "ui.show_help" => cfg.ui.show_help = parse_bool(value)?,
        "sounds.enabled" => cfg.sounds.enabled = parse_bool(value)?,
        "sounds.on_success" => cfg.sounds.on_success = parse_bool(value)?,
        "sounds.on_error" => cfg.sounds.on_error = parse_bool(value)?,
        "sounds.success_file" => cfg.sounds.success_file = value.trim().to_string(),
        "sounds.error_file" => cfg.sounds.error_file = value.trim().to_string(),
        "progress.enabled" => cfg.progress.enabled = parse_bool(value)?,
        "sounds.volume" => {
            cfg.sounds.volume = value.trim().parse::<u8>().map_err(|_| {
                Error::Config("sounds.volume must be an integer 0..=100".to_string())
            })?;
        }
        other => {
            return Err(Error::Config(format!(
                "unknown setting {other:?}; try locale, ui.theme, ui.show_help, sounds.enabled, sounds.volume, sounds.success_file, sounds.error_file, progress.enabled"
            )));
        }
    }
    cfg.validate().map_err(|message| {
        Error::Config(i18n::t(
            locale,
            Key::ConfigInvalid,
            &Vars::new().set("message", message),
        ))
    })
}

fn main() -> ExitCode {
    ux::setup_console();
    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .try_init();

    let env_locale = Locale::from_env();
    let global_cfg = GlobalConfig::load();
    // Only an existing, valid global config counts as an explicit choice. A missing
    // or broken file must not hide a per-repository locale.
    let global_locale = GlobalConfig::load_checked().ok().map(|cfg| cfg.locale);
    let mut locale = env_locale.or(global_locale).unwrap_or_default();
    let cli = Cli::parse();

    match run(cli, env_locale, global_locale, &mut locale, &global_cfg) {
        Ok(()) => {
            ux::notify_sound(&global_cfg, true);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("volt: {}", i18n::format_error(&error, locale));
            if let Some(hint) = i18n::format_hint(&error, locale) {
                eprintln!("hint: {hint}");
            }
            ux::notify_sound(&global_cfg, false);
            ExitCode::FAILURE
        }
    }
}

fn apply_repo_locale(
    repo: &Repo,
    env_override: Option<Locale>,
    global_override: Option<Locale>,
    locale: &mut Locale,
) {
    if env_override.is_none() && global_override.is_none() {
        *locale = repo.locale();
    }
}

fn run(
    cli: Cli,
    env_locale: Option<Locale>,
    global_locale: Option<Locale>,
    locale: &mut Locale,
    global_cfg: &GlobalConfig,
) -> Result<()> {
    if cli.verbose {
        tracing::debug!("verbose output enabled");
    }

    match cli.command {
        Command::Init { path } => {
            let repo = Repo::init(&path)?;
            *locale = repo.locale();

            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::Initialized,
                    &Vars::new().set("path", repo.volt_dir.display())
                )
            );
            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::FormatInfo,
                    &Vars::new()
                        .set("version", repo.config.format_version)
                        .set("chunking", &repo.config.chunking.algorithm)
                        .set("compression", &repo.config.compression.codec)
                )
            );
        }
        Command::Add { all, paths } => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let progress = ux::TaskProgress::start(
                global_cfg,
                i18n::t(*locale, Key::ProgressAdd, &Vars::new()),
            );
            let summary = if all {
                repo.add_all()?
            } else {
                repo.add(&paths)?
            };
            progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::Added,
                    &Vars::new()
                        .set("files", summary.files)
                        .set("dirs", summary.dirs)
                        .set("symlinks", summary.symlinks)
                        .set("new", summary.new_chunks)
                        .set("total", summary.total_chunks)
                        .set("size", human_size(summary.stored_bytes))
                )
            );
            if summary.healed_chunks > 0 {
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::Repaired,
                        &Vars::new().set("count", summary.healed_chunks)
                    )
                );
            }
            if summary.deltas_created + summary.deltas_reused > 0 {
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::Deltas,
                        &Vars::new()
                            .set("created", summary.deltas_created)
                            .set("reused", summary.deltas_reused)
                            .set("size", human_size(summary.delta_bytes))
                    )
                );
            }
            if summary.skipped > 0 {
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::Skipped,
                        &Vars::new().set("count", summary.skipped)
                    )
                );
            }
            if summary.ignored > 0 {
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::Ignored,
                        &Vars::new().set("count", summary.ignored)
                    )
                );
            }
            if summary.removed > 0 {
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::IndexRemoved,
                        &Vars::new().set("count", summary.removed)
                    )
                );
            }
            if summary.resolved > 0 {
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::ConflictResolved,
                        &Vars::new().set("count", summary.resolved)
                    )
                );
            }
        }
        Command::Commit { message } => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let progress = ux::TaskProgress::start(
                global_cfg,
                i18n::t(*locale, Key::ProgressCommit, &Vars::new()),
            );
            let commit = repo.commit(&message)?;
            progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::Committed,
                    &Vars::new()
                        .set("id", hash::to_hex(&commit.id[..8]))
                        .set("entries", commit.entries)
                        .set("message", &commit.message)
                )
            );
        }
        Command::Status => {
            let repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let report = repo.status()?;
            if !report.conflicts.is_empty() {
                println!("{}", i18n::t(*locale, Key::ConflictsHeading, &Vars::new()));
                for conflict in &report.conflicts {
                    println!("{}", format_conflict(*locale, conflict));
                }
            }
            print_changes(*locale, Key::StatusStaged, &report.staged);
            print_changes(*locale, Key::StatusUnstaged, &report.unstaged);
            if !report.untracked.is_empty() {
                println!("{}", i18n::t(*locale, Key::StatusUntracked, &Vars::new()));
                for path in &report.untracked {
                    println!("  {path}");
                }
            }
            if report.is_clean() {
                println!("{}", i18n::t(*locale, Key::StatusClean, &Vars::new()));
            }
        }
        Command::Diff { staged } => {
            let repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let changes = repo.diff(staged)?;
            if changes.is_empty() {
                println!("{}", i18n::t(*locale, Key::DiffNoChanges, &Vars::new()));
            } else {
                for change in &changes {
                    println!("{}", format_change(*locale, change));
                }
            }
        }
        Command::Log => {
            let repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let commits = repo.log()?;
            if commits.is_empty() {
                println!("{}", i18n::t(*locale, Key::NoCommits, &Vars::new()));
            } else {
                for commit in commits {
                    println!(
                        "{}",
                        i18n::t(
                            *locale,
                            Key::LogLine,
                            &Vars::new()
                                .set("id", hash::to_hex(&commit.id[..8]))
                                .set("date", commit.created_at)
                                .set("author", &commit.author)
                                .set("message", &commit.message)
                        )
                    );
                }
            }
        }
        Command::Branch { delete, name } => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            if delete {
                let name = name.ok_or_else(|| {
                    volt::error::Error::Config("branch --delete needs a name".to_string())
                })?;
                repo.delete_branch(&name)?;
                println!(
                    "{}",
                    i18n::t(*locale, Key::BranchDeleted, &Vars::new().set("name", &name))
                );
            } else if let Some(name) = name {
                let branch = repo.create_branch(&name)?;
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::BranchCreated,
                        &Vars::new()
                            .set("name", &branch.name)
                            .set("id", hash::to_hex(&branch.commit[..8]))
                    )
                );
            } else {
                let current = repo.current_branch()?;
                for (name, commit) in repo.list_branches()? {
                    println!(
                        "{}",
                        i18n::t(
                            *locale,
                            Key::BranchListLine,
                            &Vars::new()
                                .set("marker", if name == current { "*" } else { " " })
                                .set("name", &name)
                                .set("id", hash::to_hex(&commit[..8]))
                        )
                    );
                }
            }
        }
        Command::Tag {
            delete,
            annotate,
            message,
            name,
            source,
        } => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            if delete {
                let name = name.ok_or_else(|| {
                    volt::error::Error::Config("tag --delete needs a name".to_string())
                })?;
                repo.delete_tag(&name)?;
                println!(
                    "{}",
                    i18n::t(*locale, Key::TagDeleted, &Vars::new().set("name", &name))
                );
            } else if let Some(name) = name {
                if annotate && message.is_none() {
                    return Err(volt::error::Error::Config(
                        "annotated tag needs --message".to_string(),
                    ));
                }
                let source = source.as_deref().unwrap_or("HEAD");
                let tag = repo.create_tag(&name, source, message.as_deref())?;
                let kind = if tag.annotated {
                    i18n::t(*locale, Key::TagAnnotated, &Vars::new())
                } else {
                    i18n::t(*locale, Key::TagLightweight, &Vars::new())
                };
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::TagCreated,
                        &Vars::new()
                            .set("name", &tag.name)
                            .set("id", hash::to_hex(&tag.commit[..8]))
                            .set("kind", kind)
                    )
                );
            } else {
                if annotate || message.is_some() || source.is_some() {
                    return Err(volt::error::Error::Config(
                        "tag needs a name to create".to_string(),
                    ));
                }
                let tags = repo.list_tags()?;
                if tags.is_empty() {
                    println!("{}", i18n::t(*locale, Key::NoTags, &Vars::new()));
                }
                for tag in tags {
                    let kind = if tag.annotated {
                        i18n::t(*locale, Key::TagAnnotated, &Vars::new())
                    } else {
                        i18n::t(*locale, Key::TagLightweight, &Vars::new())
                    };
                    let detail = tag
                        .message
                        .as_deref()
                        .and_then(|message| message.lines().next())
                        .filter(|line| !line.is_empty())
                        .map(|line| format!("  {line}"))
                        .unwrap_or_default();
                    println!(
                        "{}",
                        i18n::t(
                            *locale,
                            Key::TagListLine,
                            &Vars::new()
                                .set("name", &tag.name)
                                .set("id", hash::to_hex(&tag.commit[..8]))
                                .set("kind", kind)
                                .set("detail", detail)
                        )
                    );
                }
            }
        }
        Command::Checkout { branch } => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let result = repo.checkout(&branch)?;
            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::CheckedOut,
                    &Vars::new()
                        .set("name", &result.branch)
                        .set("id", hash::to_hex(&result.commit[..8]))
                        .set("restored", result.applied.restored)
                        .set("removed", result.applied.removed)
                )
            );
            print_apply(*locale, &result.applied);
        }
        Command::Merge {
            source,
            message,
            abort,
            continue_,
            write_stages,
        } => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);

            if abort && continue_ {
                return Err(volt::error::Error::Config(
                    "merge --abort and merge --continue are mutually exclusive".to_string(),
                ));
            }
            if write_stages && (abort || continue_) {
                return Err(volt::error::Error::Config(
                    "merge --write-stages cannot be combined with --abort or --continue"
                        .to_string(),
                ));
            }
            if write_stages && source.is_none() {
                let written = repo.write_merge_stages()?;
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::StagesWritten,
                        &Vars::new().set("count", written)
                    )
                );
                return Ok(());
            }
            let result = if abort {
                if source.is_some() || message.is_some() {
                    return Err(volt::error::Error::Config(
                        "merge --abort takes no source or message".to_string(),
                    ));
                }
                repo.merge_abort()?
            } else if continue_ {
                if source.is_some() || message.is_some() {
                    return Err(volt::error::Error::Config(
                        "merge --continue takes no source or message".to_string(),
                    ));
                }
                repo.merge_continue(None)?
            } else {
                let source = source.ok_or_else(|| {
                    volt::error::Error::Config("merge needs a ref to merge".to_string())
                })?;
                repo.merge(&source, message.as_deref())?
            };

            match result.outcome {
                MergeOutcome::FastForward => println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::MergeFastForward,
                        &Vars::new()
                            .set("source", &result.source)
                            .set("id", hash::to_hex(&result.commit[..8]))
                            .set("restored", result.applied.restored)
                            .set("removed", result.applied.removed)
                    )
                ),
                MergeOutcome::UpToDate => println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::MergeUpToDate,
                        &Vars::new().set("id", hash::to_hex(&result.commit[..8]))
                    )
                ),
                MergeOutcome::Clean => println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::MergeClean,
                        &Vars::new()
                            .set("id", hash::to_hex(&result.commit[..8]))
                            .set("parents", result.parents.len())
                            .set("entries", result.entries)
                            .set("message", &result.message)
                    )
                ),
                MergeOutcome::Conflicts => {
                    println!(
                        "{}",
                        i18n::t(
                            *locale,
                            Key::MergeConflicts,
                            &Vars::new()
                                .set("count", result.conflicts.len())
                                .set("source", &result.source)
                        )
                    );
                    for conflict in &result.conflicts {
                        println!("{}", format_conflict(*locale, conflict));
                    }
                }
                MergeOutcome::Aborted => println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::MergeAborted,
                        &Vars::new()
                            .set("restored", result.applied.restored)
                            .set("removed", result.applied.removed)
                    )
                ),
            }
            if write_stages && matches!(result.outcome, MergeOutcome::Conflicts) {
                let written = repo.write_merge_stages()?;
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::StagesWritten,
                        &Vars::new().set("count", written)
                    )
                );
            }
            print_apply(*locale, &result.applied);
        }
        Command::Conflicts => {
            let repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let conflicts = repo.conflicts()?;
            if conflicts.is_empty() {
                println!("{}", i18n::t(*locale, Key::ConflictsNone, &Vars::new()));
            } else {
                println!("{}", i18n::t(*locale, Key::ConflictsHeading, &Vars::new()));
                for conflict in &conflicts {
                    println!("{}", format_conflict(*locale, conflict));
                }
            }
        }
        Command::Resolve {
            ours,
            theirs,
            all,
            paths,
        } => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            if ours == theirs {
                return Err(volt::error::Error::ResolveSide);
            }
            if all && !paths.is_empty() {
                return Err(volt::error::Error::Config(
                    "resolve --all takes no paths".to_string(),
                ));
            }
            let side = if ours {
                ResolveSide::Ours
            } else {
                ResolveSide::Theirs
            };
            let summary = if all {
                repo.resolve_all(side)?
            } else {
                repo.resolve(side, &paths)?
            };
            let side_name = i18n::t(
                *locale,
                if side == ResolveSide::Ours {
                    Key::ConflictSideOurs
                } else {
                    Key::ConflictSideTheirs
                },
                &Vars::new(),
            );
            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::ResolveResolved,
                    &Vars::new()
                        .set("count", summary.resolved)
                        .set("side", side_name)
                        .set("removed", summary.removed)
                )
            );
        }
        Command::Restore {
            source,
            force,
            paths,
        } => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let result = repo.restore(&source, &paths, force)?;
            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::Restored,
                    &Vars::new()
                        .set("source", &result.source)
                        .set("restored", result.applied.restored)
                        .set("removed", result.applied.removed)
                )
            );
            print_apply(*locale, &result.applied);
        }
        Command::LsFiles => {
            let repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            println!("{}", i18n::t(*locale, Key::LsHeader, &Vars::new()));
            for entry in repo.list_entries()? {
                let id = entry
                    .file_id
                    .as_ref()
                    .map(|hash| volt::hash::to_hex(&hash[..8]))
                    .unwrap_or_else(|| "--------".to_string());
                println!(
                    "{:04o}  {:>10}  {:<7}  {}  {}",
                    entry.mode, entry.size, entry.kind, id, entry.path
                );
            }
        }
        Command::Hash { path } => {
            let repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let (id, chunks, size) = repo.inspect_file(&path)?;
            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::HashInfo,
                    &Vars::new()
                        .set("id", volt::hash::to_hex(&id))
                        .set("chunks", chunks)
                        .set("size", human_size(size))
                )
            );
        }
        Command::Doctor => {
            let repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let progress = ux::TaskProgress::start(
                global_cfg,
                i18n::t(*locale, Key::ProgressDoctor, &Vars::new()),
            );
            let report = repo.doctor()?;
            progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
            println!(
                "{}",
                i18n::t(
                    *locale,
                    Key::DoctorChecked,
                    &Vars::new()
                        .set("checked", report.checked)
                        .set("missing", report.missing)
                        .set("corrupt", report.corrupt)
                )
            );
            if report.is_ok() {
                println!("{}", i18n::t(*locale, Key::DoctorHealthy, &Vars::new()));
            } else {
                return Err(volt::error::Error::Integrity(i18n::t(
                    *locale,
                    Key::DoctorFailed,
                    &Vars::new()
                        .set("missing", report.missing)
                        .set("corrupt", report.corrupt),
                )));
            }
        }
        Command::Gc => {
            let mut repo = Repo::discover(&PathBuf::from("."))?;
            apply_repo_locale(&repo, env_locale, global_locale, locale);
            let progress = ux::TaskProgress::start(
                global_cfg,
                i18n::t(*locale, Key::ProgressGc, &Vars::new()),
            );
            let report = repo.gc()?;
            progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
            if report.packs == 0 {
                println!("{}", i18n::t(*locale, Key::NoLoose, &Vars::new()));
            } else {
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::Packed,
                        &Vars::new()
                            .set("chunks", report.chunks)
                            .set("packs", report.packs)
                            .set("bytes", human_size(report.bytes))
                            .set("removed", report.loose_removed)
                    )
                );
            }
        }
        Command::Bundle { action } => match action {
            BundleAction::Create {
                path,
                base,
                encrypt,
                passphrase_env,
            } => {
                let repo = Repo::discover(&PathBuf::from("."))?;
                apply_repo_locale(&repo, env_locale, global_locale, locale);
                let passphrase = if encrypt {
                    let secret = bundle_passphrase(&passphrase_env)?;
                    if secret.is_none() {
                        return Err(volt::error::Error::Bundle(format!(
                            "--encrypt needs a passphrase in {passphrase_env}"
                        )));
                    }
                    secret
                } else {
                    None
                };
                let progress = ux::TaskProgress::start(
                    global_cfg,
                    i18n::t(*locale, Key::ProgressBundle, &Vars::new()),
                );
                let report = repo.bundle_create_with_secret(&path, &base, passphrase.as_deref())?;
                progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
                print_bundle(*locale, Key::BundleCreated, &report, &path);
                if encrypt {
                    print_bundle_encrypted(*locale);
                }
            }
            BundleAction::Verify {
                path,
                base,
                passphrase_env,
            } => {
                let links = base.len() + 1;
                let passphrase = bundle_passphrase(&passphrase_env)?;
                let report = if base.is_empty() {
                    Repo::bundle_verify_with_secret(&path, passphrase.as_deref())?
                } else {
                    let mut chain = base;
                    chain.push(path.clone());
                    Repo::bundle_verify_chain_with_secret(&chain, passphrase.as_deref())?
                };
                print_bundle(*locale, Key::BundleVerified, &report, &path);
                print_bundle_chain(*locale, links);
            }
            BundleAction::Import {
                path,
                destination,
                base,
                passphrase_env,
            } => {
                let links = base.len() + 1;
                let passphrase = bundle_passphrase(&passphrase_env)?;
                let report = if base.is_empty() {
                    Repo::bundle_import_chain_with_secret(
                        std::slice::from_ref(&path),
                        &destination,
                        passphrase.as_deref(),
                    )?
                } else {
                    let mut chain = base;
                    chain.push(path.clone());
                    Repo::bundle_import_chain_with_secret(
                        &chain,
                        &destination,
                        passphrase.as_deref(),
                    )?
                };
                if env_locale.is_none() && global_locale.is_none() {
                    let config_path = destination.join(".volt/config.toml");
                    if let Ok(text) = fs::read_to_string(&config_path) {
                        if let Ok(config) = Config::parse(&text) {
                            *locale = config.locale;
                        }
                    }
                }
                print_bundle(*locale, Key::BundleImported, &report, &destination);
                print_bundle_chain(*locale, links);
            }
            BundleAction::Push {
                path,
                url,
                base,
                token_env,
                passphrase_env,
            } => {
                let passphrase = bundle_passphrase(&passphrase_env)?;
                let links = base.len() + 1;
                let bundle_report = if base.is_empty() {
                    Repo::bundle_verify_with_secret(&path, passphrase.as_deref())?
                } else {
                    let mut chain = base;
                    chain.push(path.clone());
                    Repo::bundle_verify_chain_with_secret(&chain, passphrase.as_deref())?
                };
                let transfer_report =
                    transfer::push(&path, &url, bundle_token(&token_env)?.as_deref())?;
                print_bundle(*locale, Key::BundleVerified, &bundle_report, &path);
                print_bundle_chain(*locale, links);
                print_bundle_transfer(*locale, Key::BundlePushed, &transfer_report, &url);
            }
            BundleAction::Pull {
                url,
                path,
                base,
                token_env,
                passphrase_env,
            } => {
                if path.exists() {
                    return Err(volt::error::Error::AlreadyExists(path));
                }
                let parent = path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| std::path::Path::new("."));
                fs::create_dir_all(parent)?;
                let staging = tempfile::Builder::new()
                    .prefix(".volt-pull-")
                    .tempdir_in(parent)?;
                let staged = staging.path().join("bundle.volt");
                let transfer_report =
                    transfer::pull(&url, &staged, bundle_token(&token_env)?.as_deref())?;
                let passphrase = bundle_passphrase(&passphrase_env)?;
                let links = base.len() + 1;
                let chain_paths = if base.is_empty() {
                    vec![staged.clone()]
                } else {
                    let mut chain = base;
                    chain.push(staged.clone());
                    chain
                };
                let bundle_report =
                    Repo::bundle_verify_chain_with_secret(&chain_paths, passphrase.as_deref())?;
                fs::rename(&staged, &path)?;
                print_bundle_transfer(*locale, Key::BundlePulled, &transfer_report, &url);
                print_bundle(*locale, Key::BundleVerified, &bundle_report, &path);
                print_bundle_chain(*locale, links);
            }
            BundleAction::Registry { action } => match action {
                RegistryAction::Add {
                    source,
                    name,
                    base,
                    token_env,
                    passphrase_env,
                } => {
                    let token = bundle_token(&token_env)?;
                    let passphrase = bundle_passphrase(&passphrase_env)?;
                    let mut sources = base;
                    sources.push(source);
                    let path = registry::default_path()?;
                    let entry = registry::add(
                        &path,
                        name,
                        &sources,
                        token.as_deref(),
                        passphrase.as_deref(),
                    )?;
                    println!(
                        "{}",
                        i18n::t(
                            *locale,
                            Key::RegistryAdded,
                            &Vars::new()
                                .set("name", &entry.name)
                                .set("links", entry.links())
                                .set("path", path.display())
                        )
                    );
                }
                RegistryAction::List { token_env } => {
                    let token = bundle_token(&token_env)?;
                    let path = registry::default_path()?;
                    for listed in registry::list(&path, token.as_deref())? {
                        print_registry_entry(*locale, &listed);
                    }
                }
                RegistryAction::Pick {
                    manifest,
                    token_env,
                } => {
                    let filter = registry_manifest_filter(manifest.as_deref())?;
                    let token = bundle_token(&token_env)?;
                    let path = registry::default_path()?;
                    match registry::pick(&path, filter.as_deref(), token.as_deref())? {
                        Some(entry) => print_registry_pick(*locale, &entry),
                        None => {
                            println!("{}", i18n::t(*locale, Key::RegistryNoMatch, &Vars::new()))
                        }
                    }
                }
                RegistryAction::Import {
                    destination,
                    manifest,
                    token_env,
                    passphrase_env,
                } => {
                    let filter = registry_manifest_filter(manifest.as_deref())?;
                    let token = bundle_token(&token_env)?;
                    let passphrase = bundle_passphrase(&passphrase_env)?;
                    let path = registry::default_path()?;
                    let entry = registry::pick(&path, filter.as_deref(), token.as_deref())?
                        .ok_or_else(|| {
                            Error::Registry("no available matching bundle".to_string())
                        })?;
                    let materialized = registry::materialize_entry(&entry, token.as_deref())?;
                    let report = Repo::bundle_import_chain_with_secret(
                        &materialized.paths,
                        &destination,
                        passphrase.as_deref(),
                    )?;
                    if env_locale.is_none() {
                        let config_path = destination.join(".volt/config.toml");
                        if let Ok(text) = fs::read_to_string(&config_path) {
                            if let Ok(config) = Config::parse(&text) {
                                *locale = config.locale;
                            }
                        }
                    }
                    print_bundle(*locale, Key::BundleImported, &report, &destination);
                    print_bundle_chain(*locale, entry.links());
                    println!(
                        "{}",
                        i18n::t(
                            *locale,
                            Key::RegistryImported,
                            &Vars::new()
                                .set("name", &entry.name)
                                .set("path", destination.display())
                        )
                    );
                }
            },
        },
        Command::Tui { path } => {
            volt::tui::run_tui(&path)?;
        }
        Command::Config { action } => match action {
            ConfigAction::Show => {
                let path = GlobalConfig::path()
                    .ok_or_else(|| Error::Config("home directory not found".to_string()))?;
                let cfg = if path.exists() {
                    GlobalConfig::load_checked().map_err(|message| {
                        Error::Config(i18n::t(
                            *locale,
                            Key::ConfigInvalid,
                            &Vars::new().set("message", message),
                        ))
                    })?
                } else {
                    GlobalConfig::default()
                };
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::ConfigShown,
                        &Vars::new().set("path", path.display())
                    )
                );
                let text =
                    toml::to_string_pretty(&cfg).map_err(|e| Error::Config(e.to_string()))?;
                print!("{text}");
            }
            ConfigAction::Init => {
                let path = GlobalConfig::path()
                    .ok_or_else(|| Error::Config("home directory not found".to_string()))?;
                let existed = path.exists();
                let path = GlobalConfig::ensure_exists().ok_or_else(|| {
                    Error::Config("could not create the global config".to_string())
                })?;
                let key = if existed {
                    Key::ConfigShown
                } else {
                    Key::ConfigCreated
                };
                println!(
                    "{}",
                    i18n::t(*locale, key, &Vars::new().set("path", path.display()))
                );
            }
            ConfigAction::Set { key, value } => {
                let mut cfg = if GlobalConfig::path().map(|p| p.exists()).unwrap_or(false) {
                    GlobalConfig::load_checked().map_err(|message| {
                        Error::Config(i18n::t(
                            *locale,
                            Key::ConfigInvalid,
                            &Vars::new().set("message", message),
                        ))
                    })?
                } else {
                    GlobalConfig::default()
                };
                apply_global_setting(&mut cfg, &key, &value, *locale)?;
                let path = cfg.save().map_err(Error::Config)?;
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::ConfigSet,
                        &Vars::new()
                            .set("key", &key)
                            .set("value", &value)
                            .set("path", path.display())
                    )
                );
            }
        },
        Command::Git { action } => match action {
            GitAction::Export {
                destination,
                source,
                branch,
                email,
            } => {
                let mut repo = Repo::discover(&PathBuf::from("."))?;
                apply_repo_locale(&repo, env_locale, global_locale, locale);
                let progress = ux::TaskProgress::start(
                    global_cfg,
                    i18n::t(*locale, Key::ProgressGitExport, &Vars::new()),
                );
                let summary =
                    repo.git_export(&destination, &source, branch.as_deref(), email.as_deref())?;
                progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
                print_git_export(*locale, &summary, &destination);
                print_git_fidelity(*locale, summary.metadata);
            }
            GitAction::Import {
                source,
                destination,
                reference,
                branch,
            } => {
                let remote = volt::git_protocol::is_remote_url(&source);
                let progress = ux::TaskProgress::start(
                    global_cfg,
                    i18n::t(*locale, Key::ProgressGitImport, &Vars::new()),
                );
                let summary = if remote {
                    let wanted = (reference != "HEAD").then_some(reference.as_str());
                    clone_git(
                        &source,
                        &destination,
                        wanted,
                        branch.as_deref(),
                        "VOLT_BUNDLE_TOKEN",
                    )?
                } else {
                    Repo::git_import(
                        Path::new(&source),
                        &destination,
                        &reference,
                        branch.as_deref(),
                        None,
                    )?
                };
                progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
                if env_locale.is_none() && global_locale.is_none() {
                    let config_path = destination.join(".volt/config.toml");
                    if let Ok(text) = fs::read_to_string(&config_path) {
                        if let Ok(config) = Config::parse(&text) {
                            *locale = config.locale;
                        }
                    }
                }
                if remote {
                    print_git_cloned(*locale, &summary, &destination);
                } else {
                    print_git_import(*locale, &summary, &destination);
                }
                print_git_fidelity(*locale, summary.metadata);
            }
            GitAction::Clone {
                source,
                destination,
                reference,
                branch,
                token_env,
            } => {
                let progress = ux::TaskProgress::start(
                    global_cfg,
                    i18n::t(*locale, Key::ProgressGitImport, &Vars::new()),
                );
                let summary = clone_git(
                    &source,
                    &destination,
                    reference.as_deref(),
                    branch.as_deref(),
                    &token_env,
                )?;
                progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
                if env_locale.is_none() && global_locale.is_none() {
                    let config_path = destination.join(".volt/config.toml");
                    if let Ok(text) = fs::read_to_string(&config_path) {
                        if let Ok(config) = Config::parse(&text) {
                            *locale = config.locale;
                        }
                    }
                }
                print_git_cloned(*locale, &summary, &destination);
                print_git_fidelity(*locale, summary.metadata);
            }
            GitAction::Push {
                destination,
                source,
                branch,
                email,
                force,
                token_env,
            } => {
                let progress = ux::TaskProgress::start(
                    global_cfg,
                    i18n::t(*locale, Key::ProgressGitPush, &Vars::new()),
                );
                let summary = push_git(
                    &destination,
                    &source,
                    branch.as_deref(),
                    email.as_deref(),
                    force,
                    &token_env,
                )?;
                progress.finish(i18n::t(*locale, Key::Done, &Vars::new()));
                println!(
                    "{}",
                    i18n::t(
                        *locale,
                        Key::GitPushed,
                        &Vars::new()
                            .set("commits", summary.commits)
                            .set("url", &destination)
                            .set("branch", &summary.branch)
                            .set("sha", volt::git::to_hex(&summary.git_sha))
                    )
                );
                print_git_tags(*locale, summary.tags);
                print_git_fidelity(*locale, summary.metadata);
            }
            GitAction::Fetch {
                source,
                destination,
                reference,
                branch,
                token_env,
            } => {
                let summary = Repo::git_fetch(
                    &source,
                    &destination,
                    reference.as_deref(),
                    branch.as_deref(),
                    bundle_token(&token_env)?.as_deref(),
                )?;
                if env_locale.is_none() && global_locale.is_none() {
                    let config_path = destination.join(".volt/config.toml");
                    if let Ok(text) = fs::read_to_string(&config_path) {
                        if let Ok(config) = Config::parse(&text) {
                            *locale = config.locale;
                        }
                    }
                }
                print_git_import(*locale, &summary, &destination);
                print_git_fidelity(*locale, summary.metadata);
                println!("{}", i18n::t(*locale, Key::GitRemoteSnapshot, &Vars::new()));
            }
        },
    }
    Ok(())
}
