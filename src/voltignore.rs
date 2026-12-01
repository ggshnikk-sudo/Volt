//! `.voltignore`: gitignore syntax, applied at `volt add` time.
//!
//! The pattern parser comes from the `ignore` crate's `GitignoreBuilder`, so
//! comments, escapes, anchors, directory-only rules, `**`, `?`, classes and
//! negations behave exactly like `.gitignore`. Volt reads every `.voltignore`
//! in the worktree; deeper files override shallower ones, and a directory
//! excluded by a parent rule is never descended into.

use std::path::{Path, PathBuf};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::Match;
use walkdir::WalkDir;

use crate::error::{Error, Result};
use crate::store::layout;

pub const IGNORE_FILE: &str = ".voltignore";

#[derive(Debug)]
struct Scope {
    base: PathBuf,
    matcher: Gitignore,
}

#[derive(Debug, Default)]
pub struct VoltIgnore {
    scopes: Vec<Scope>,
}

impl VoltIgnore {
    /// Read all `.voltignore` files below `root`, shallowest first.
    pub fn load(root: &Path) -> Result<Self> {
        let volt_dir = root.join(layout::VOLT_DIR);
        let mut scopes = Vec::new();

        for entry in WalkDir::new(root)
            .into_iter()
            .filter_entry(|entry| !entry.path().starts_with(&volt_dir))
        {
            let entry = entry.map_err(|error| Error::Walk(error.to_string()))?;
            if !entry.file_type().is_file() || entry.file_name() != IGNORE_FILE {
                continue;
            }

            let file = entry.path();
            let base = file
                .parent()
                .ok_or_else(|| Error::Walk(format!("no parent for {}", file.display())))?
                .to_path_buf();
            let mut builder = GitignoreBuilder::new(&base);
            if let Some(error) = builder.add(file) {
                return Err(Error::Config(format!(
                    "invalid {}: {}",
                    file.display(),
                    error
                )));
            }
            let matcher = builder
                .build()
                .map_err(|error| Error::Config(format!("invalid {}: {}", file.display(), error)))?;
            scopes.push(Scope { base, matcher });
        }

        scopes.sort_by_key(|scope| scope.base.components().count());
        Ok(Self { scopes })
    }

    /// True when `path` is ignored. `is_dir` must describe `path` itself.
    ///
    /// Parent directories are always tested as directories. A parent excluded
    /// by a shallow rule stops the walk: deeper `.voltignore` files cannot
    /// re-include something below an excluded directory, just like Git.
    pub fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        let mut ignored = false;

        for scope in &self.scopes {
            let Ok(relative) = path.strip_prefix(&scope.base) else {
                continue;
            };
            if relative.as_os_str().is_empty() {
                continue;
            }

            let mut ancestors = Vec::new();
            let mut parent = relative.parent();
            while let Some(value) = parent {
                if !value.as_os_str().is_empty() {
                    ancestors.push(value);
                }
                parent = value.parent();
            }

            for ancestor in ancestors.into_iter().rev() {
                match scope.matcher.matched(scope.base.join(ancestor), true) {
                    Match::Ignore(_) => return true,
                    Match::Whitelist(_) => ignored = false,
                    Match::None => {}
                }
            }

            match scope.matcher.matched(path, is_dir) {
                Match::Ignore(_) => ignored = true,
                Match::Whitelist(_) => ignored = false,
                Match::None => {}
            }

            // Git never reads an ignore file inside a directory it excluded.
            if is_dir && ignored {
                return true;
            }
        }

        ignored
    }
}
