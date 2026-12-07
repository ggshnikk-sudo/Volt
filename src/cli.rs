use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "volt",
    version,
    about = "Volt — version control for large data with SQL metadata"
)]
pub struct Cli {
    /// Show debug details (RUST_LOG=volt=debug also works).
    #[arg(long, global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a new repository (empty path means current directory).
    Init {
        #[arg(default_value = ".")]
        path: PathBuf,
    },

    /// Chunk, hash, compress and record files/directories in SQL.
    /// Paths matching .voltignore are skipped (gitignore syntax).
    Add {
        /// Also remove deleted paths from the index. Paths default to the worktree root.
        #[arg(short = 'A', long)]
        all: bool,

        #[arg(required_unless_present = "all")]
        paths: Vec<PathBuf>,
    },

    /// Freeze the current index into an immutable commit.
    Commit {
        #[arg(short, long)]
        message: String,
    },

    /// Compare HEAD, the index and the worktree.
    Status,

    /// Show changes from HEAD. Use --staged for HEAD -> index.
    Diff {
        #[arg(long)]
        staged: bool,
    },

    /// Show commits, newest first.
    Log,

    /// List branches, create one, or delete one with --delete.
    Branch {
        #[arg(short = 'd', long, requires = "name")]
        delete: bool,

        name: Option<String>,
    },

    /// List tags, create one, or delete one with --delete.
    Tag {
        #[arg(
            short = 'd',
            long,
            requires = "name",
            conflicts_with_all = ["message", "source", "annotate"]
        )]
        delete: bool,

        /// Create an annotated tag; requires --message.
        #[arg(short = 'a', long, requires = "message")]
        annotate: bool,

        #[arg(short, long)]
        message: Option<String>,

        name: Option<String>,

        /// Commit, branch or tag to tag; defaults to HEAD.
        #[arg(value_name = "REF")]
        source: Option<String>,
    },

    /// Switch HEAD to a branch and update the worktree.
    Checkout { branch: String },

    /// Merge a commit, branch or ref into the current branch.
    Merge {
        #[arg(value_name = "REF")]
        source: Option<String>,

        #[arg(short, long)]
        message: Option<String>,

        /// Discard an in-progress merge and restore HEAD.
        #[arg(long)]
        abort: bool,

        /// Commit the staged result of a conflicted merge.
        #[arg(long = "continue")]
        continue_: bool,

        /// Write base/ours/theirs copies to .volt/conflicts for manual comparison.
        #[arg(long)]
        write_stages: bool,
    },

    /// List unresolved conflicts of an in-progress merge.
    Conflicts,

    /// Resolve conflicted paths by taking one side of the merge.
    Resolve {
        /// Take the version from HEAD.
        #[arg(long)]
        ours: bool,

        /// Take the version from the merged ref.
        #[arg(long)]
        theirs: bool,

        /// Resolve every conflicted path.
        #[arg(long)]
        all: bool,

        #[arg(required_unless_present = "all")]
        paths: Vec<PathBuf>,
    },

    /// Restore paths from a commit or branch (default: HEAD).
    Restore {
        #[arg(long, value_name = "REF", default_value = "HEAD")]
        source: String,

        /// Discard local changes that would be overwritten.
        #[arg(short, long)]
        force: bool,

        paths: Vec<String>,
    },

    /// List recorded paths and their saved metadata.
    LsFiles,

    /// Show the content ID and chunk count of a file without adding it.
    Hash { path: PathBuf },

    /// Verify that every chunk referenced by SQL exists and hashes correctly.
    Doctor,

    /// Pack loose chunks into pack files and drop their loose copies.
    Gc,

    /// Create, verify or import a streaming repository bundle.
    Bundle {
        #[command(subcommand)]
        action: BundleAction,
    },

    /// Open the Volt mini-IDE (terminal UI).
    Tui {
        /// Start in this directory instead of the current one.
        #[arg(default_value = ".")]
        path: PathBuf,
    },

    /// Show or edit the global ~/.voltconfig/config.toml.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// Bridge between Volt and Git repositories; metadata travels in Git notes.
    Git {
        #[command(subcommand)]
        action: GitAction,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigAction {
    /// Print the effective global config and its source.
    Show,

    /// Create ~/.voltconfig/config.toml with defaults if it is missing.
    Init,

    /// Change one setting in the global config.
    Set {
        /// Setting name, e.g. locale, ui.theme, sounds.enabled, sounds.volume, sounds.success_file, progress.enabled.
        key: String,

        /// New value.
        value: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum BundleAction {
    /// Write a streaming bundle, optionally relative to previous bundles.
    Create {
        #[arg(value_name = "FILE")]
        path: PathBuf,

        /// Previous bundles in root → incremental order (repeatable).
        #[arg(long = "base", value_name = "FILE")]
        base: Vec<PathBuf>,

        /// Encrypt the bundle with Argon2id + ChaCha20-Poly1305.
        #[arg(long)]
        encrypt: bool,

        /// Environment variable holding the passphrase (never passed in argv).
        #[arg(
            long = "passphrase-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_PASSPHRASE"
        )]
        passphrase_env: String,
    },

    /// Check a bundle's manifest and every entry checksum.
    Verify {
        #[arg(value_name = "FILE")]
        path: PathBuf,

        /// Previous bundles in root → incremental order (repeatable).
        #[arg(long = "base", value_name = "FILE")]
        base: Vec<PathBuf>,

        /// Environment variable holding the passphrase for encrypted bundles.
        #[arg(
            long = "passphrase-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_PASSPHRASE"
        )]
        passphrase_env: String,
    },

    /// Import a verified bundle into a new worktree directory.
    Import {
        #[arg(value_name = "FILE")]
        path: PathBuf,

        #[arg(value_name = "DEST")]
        destination: PathBuf,

        /// Previous bundles in root → incremental order (repeatable).
        #[arg(long = "base", value_name = "FILE")]
        base: Vec<PathBuf>,

        /// Environment variable holding the passphrase for encrypted bundles.
        #[arg(
            long = "passphrase-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_PASSPHRASE"
        )]
        passphrase_env: String,
    },

    /// Upload a verified bundle over HTTP(S) with PUT.
    Push {
        #[arg(value_name = "FILE")]
        path: PathBuf,

        #[arg(value_name = "URL")]
        url: String,

        /// Bundles forming the chain to verify before upload (repeatable).
        #[arg(long = "base", value_name = "FILE")]
        base: Vec<PathBuf>,

        /// Environment variable holding the bearer token.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,

        /// Environment variable holding the passphrase for encrypted bundles.
        #[arg(
            long = "passphrase-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_PASSPHRASE"
        )]
        passphrase_env: String,
    },

    /// Download and verify a bundle over HTTP(S) into a new file.
    Pull {
        #[arg(value_name = "URL")]
        url: String,

        #[arg(value_name = "FILE")]
        path: PathBuf,

        /// Local bundles preceding the downloaded one in the chain (repeatable).
        #[arg(long = "base", value_name = "FILE")]
        base: Vec<PathBuf>,

        /// Environment variable holding the bearer token.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,

        /// Environment variable holding the passphrase for encrypted bundles.
        #[arg(
            long = "passphrase-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_PASSPHRASE"
        )]
        passphrase_env: String,
    },

    /// Maintain a registry of verified bundle chains and import from it.
    Registry {
        #[command(subcommand)]
        action: RegistryAction,
    },
}

#[derive(Debug, Subcommand)]
pub enum RegistryAction {
    /// Verify and register a bundle chain (sources in root → incremental order).
    Add {
        /// Local bundle file or HTTP(S) URL.
        #[arg(value_name = "SOURCE")]
        source: String,

        /// Short name; defaults to the final manifest prefix.
        #[arg(long)]
        name: Option<String>,

        /// Base bundles in root → incremental order (files or URLs, repeatable).
        #[arg(long = "base", value_name = "SOURCE")]
        base: Vec<String>,

        /// Environment variable holding the bearer token for URL sources.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,

        /// Environment variable holding the passphrase for encrypted bundles.
        #[arg(
            long = "passphrase-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_PASSPHRASE"
        )]
        passphrase_env: String,
    },

    /// List registry entries with availability flags.
    List {
        /// Environment variable holding the bearer token for URL sources.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,
    },

    /// Pick the freshest available compatible bundle.
    Pick {
        /// Require an entry whose final bundle has this BLAKE3 manifest.
        #[arg(long, value_name = "HEX")]
        manifest: Option<String>,

        /// Environment variable holding the bearer token for URL sources.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,
    },

    /// Import the best available registry entry into a new worktree.
    Import {
        #[arg(value_name = "DEST")]
        destination: PathBuf,

        /// Require an entry whose final bundle has this BLAKE3 manifest.
        #[arg(long, value_name = "HEX")]
        manifest: Option<String>,

        /// Environment variable holding the bearer token for URL sources.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,

        /// Environment variable holding the passphrase for encrypted bundles.
        #[arg(
            long = "passphrase-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_PASSPHRASE"
        )]
        passphrase_env: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum GitAction {
    /// Export a Volt commit and its ancestors into a bare Git repository.
    Export {
        #[arg(value_name = "DEST")]
        destination: PathBuf,

        /// Volt ref, short branch name or commit prefix to export.
        #[arg(long, default_value = "HEAD")]
        source: String,

        /// Git branch to create; defaults to the Volt branch.
        #[arg(long, value_name = "NAME")]
        branch: Option<String>,

        /// Author email in exported Git commits (VOLT_GIT_EMAIL also works).
        #[arg(long, value_name = "EMAIL")]
        email: Option<String>,
    },
    /// Import a local Git repository or Git URL with full history.
    Import {
        /// Local Git repository or any Git URL, e.g. `https://example.com/team/repo.git`.
        #[arg(value_name = "SOURCE")]
        source: String,

        #[arg(value_name = "DEST")]
        destination: PathBuf,

        /// Git ref to import; defaults to HEAD.
        #[arg(long, default_value = "HEAD")]
        reference: String,

        /// Volt branch to create; defaults to the Git branch.
        #[arg(long, value_name = "NAME")]
        branch: Option<String>,
    },

    /// Clone a Git URL with its full history into a new Volt repository.
    Clone {
        /// Git URL, e.g. https://example.com/team/repo.git.
        #[arg(value_name = "URL")]
        source: String,

        #[arg(value_name = "DEST")]
        destination: PathBuf,

        /// Git ref to import; defaults to HEAD.
        #[arg(long, value_name = "REF")]
        reference: Option<String>,

        /// Volt branch to create; defaults to the Git branch.
        #[arg(long, value_name = "NAME")]
        branch: Option<String>,

        /// Environment variable holding the token for private repositories.
        /// VOLT_GIT_TOKEN is read as a fallback.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,
    },

    /// Export Volt history and push it to a Git remote over the Git protocol.
    Push {
        /// Git URL or local path to push to.
        #[arg(value_name = "URL")]
        destination: String,

        /// Volt ref, short branch name or commit prefix to export.
        #[arg(long, default_value = "HEAD")]
        source: String,

        /// Git branch to push; defaults to the Volt branch.
        #[arg(long, value_name = "NAME")]
        branch: Option<String>,

        /// Author email in exported Git commits (VOLT_GIT_EMAIL also works).
        #[arg(long, value_name = "EMAIL")]
        email: Option<String>,

        /// Overwrite the remote branch even if it has commits not present locally.
        #[arg(long)]
        force: bool,

        /// Environment variable holding the token for private remotes.
        /// VOLT_GIT_TOKEN is read as a fallback.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,
    },

    /// Fetch the latest GitHub commit snapshot into a new Volt repository.
    Fetch {
        /// GitHub repository URL, e.g. https://github.com/OWNER/REPO.
        #[arg(value_name = "URL")]
        source: String,

        #[arg(value_name = "DEST")]
        destination: PathBuf,

        /// Branch, tag or SHA to fetch; defaults to the repository default branch.
        #[arg(long, value_name = "REF")]
        reference: Option<String>,

        /// Volt branch to create; defaults to the fetched branch.
        #[arg(long, value_name = "NAME")]
        branch: Option<String>,

        /// Environment variable holding the bearer token for private repositories.
        #[arg(
            long = "token-env",
            value_name = "VAR",
            default_value = "VOLT_BUNDLE_TOKEN"
        )]
        token_env: String,
    },
}
