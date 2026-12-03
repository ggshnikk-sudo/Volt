use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a Volt repository (no .volt found from {0})")]
    NotARepo(PathBuf),

    #[error("a Volt repository already exists at {0}")]
    AlreadyExists(PathBuf),

    #[error("destination {0} is not empty")]
    DestinationNotEmpty(PathBuf),

    #[error("path {0} is outside the repository worktree")]
    OutsideRepo(PathBuf),

    #[error("unsupported path {0}: expected a file, directory or symlink")]
    UnsupportedKind(PathBuf),

    #[error("invalid repository configuration: {0}")]
    Config(String),

    #[error("delta codec error: {0}")]
    Delta(String),

    #[error("extended attribute error: {0}")]
    Xattr(String),

    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("chunker error: {0}")]
    Chunker(String),

    #[error("pipeline error: {0}")]
    Pipeline(String),

    #[error("directory walk error: {0}")]
    Walk(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("repository integrity check failed: {0}")]
    Integrity(String),

    #[error("nothing to commit: no staged changes")]
    EmptyCommit,

    #[error("no commits yet")]
    NoCommits,

    #[error("invalid path {0}: expected a relative path inside the worktree")]
    InvalidPath(String),

    #[error("invalid ref name {0}")]
    InvalidRef(String),

    #[error("branch {0} already exists")]
    BranchExists(String),

    #[error("branch {0} not found")]
    BranchNotFound(String),

    #[error("cannot delete branch {0}: it is checked out")]
    CurrentBranch(String),

    #[error("local changes would be overwritten; pass --force to discard them")]
    DirtyWorktree,

    #[error("commit {0} not found")]
    CommitNotFound(String),

    #[error("path {0} is not in the target commit")]
    PathNotInCommit(String),

    #[error("a merge is already in progress; continue or abort it first")]
    MergeInProgress,

    #[error("no merge in progress")]
    NoMergeInProgress,

    #[error("no common ancestor between HEAD and {0}; unrelated histories are not merged in v1")]
    NoMergeBase(String),

    #[error("{0} unresolved conflict(s); resolve them and run `volt merge --continue`")]
    UnresolvedConflicts(usize),

    #[error("choose exactly one of --ours or --theirs")]
    ResolveSide,

    #[error("path {0} is not conflicted in the current merge")]
    PathNotConflicted(String),

    #[error("invalid or damaged bundle: {0}")]
    Bundle(String),

    #[error("network transfer failed: {0}")]
    Network(String),

    #[error("bundle registry error: {0}")]
    Registry(String),

    #[error("Git bridge error: {0}")]
    Git(String),

    #[error("configuration parse error: {0}")]
    Toml(#[from] toml::de::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// A short actionable hint for the CLI. Keeps error messages calm and human.
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Self::NotARepo(_) => Some("Run `volt init <path>` first."),
            Self::AlreadyExists(_) => Some("Use the existing repository or choose another path."),
            Self::DestinationNotEmpty(_) => {
                Some("Choose an empty directory, or remove unrelated files before importing.")
            }
            Self::UnsupportedKind(_) => {
                Some("Only regular files, directories and symlinks are supported in v1.")
            }
            Self::Config(_) => Some("Edit .volt/config.toml or delete it to regenerate defaults."),
            Self::Delta(_) => {
                Some("The delta is only a cache; rebuild it with a fresh `volt add`.")
            }
            Self::DirtyWorktree => {
                Some("Commit or restore your changes, or pass --force to discard them.")
            }
            Self::BranchNotFound(_) => Some("Run `volt branch <name>` to create one."),
            Self::NoCommits => Some("Run `volt add --all && volt commit -m \"...\"` first."),
            Self::Xattr(_) => {
                Some("Check filesystem support and permissions for extended attributes.")
            }
            Self::MergeInProgress => Some("Run `volt merge --continue` or `volt merge --abort`."),
            Self::UnresolvedConflicts(_) => {
                Some("Edit the paths, run `volt add <path>`, then `volt merge --continue`.")
            }
            Self::NoMergeBase(_) => {
                Some("Use `volt checkout` or `volt restore` for unrelated histories.")
            }
            Self::ResolveSide => {
                Some("Use `volt resolve --ours <path>` or `volt resolve --theirs <path>`.")
            }
            Self::PathNotConflicted(_) => Some("Run `volt conflicts` to list conflicted paths."),
            Self::Bundle(_) => Some("Run `volt bundle verify <file>` to locate the damage."),
            Self::Network(_) => {
                Some("Check the URL and set the token env variable (--token-env) if needed.")
            }
            Self::Registry(_) => {
                Some("Run `volt bundle registry add <FILE|URL> [--base <SOURCE>...]` first.")
            }
            Self::Git(_) => {
                Some("Use `volt git export <DEST>` or `volt git import <SOURCE> <DEST>`.")
            }
            _ => None,
        }
    }
}
