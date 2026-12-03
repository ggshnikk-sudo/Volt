//! Git transport implemented through libgit2, with no external `git` process.
//!
//! Credentials come from the environment, an SSH agent, the OS keyring, or
//! the GitHub CLI config file. Nothing is passed in argv or written into `.volt`.

use std::env;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use git2::{
    build::{CloneLocal, RepoBuilder},
    Cred, CredentialType, Error as GitError, FetchOptions, PushOptions, RemoteCallbacks,
    Repository,
};

use crate::error::{Error, Result};

fn git_error(action: &str, error: GitError) -> Error {
    Error::Git(format!("{action} failed: {error}"))
}

fn gh_hosts_path() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("GH_CONFIG_DIR") {
        return Some(Path::new(&dir).join("hosts.yml"));
    }
    if cfg!(windows) {
        if let Some(appdata) = env::var_os("APPDATA") {
            return Some(Path::new(&appdata).join("GitHub CLI").join("hosts.yml"));
        }
    } else if let Some(config) = env::var_os("XDG_CONFIG_HOME") {
        return Some(Path::new(&config).join("gh").join("hosts.yml"));
    }
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"))?;
    Some(
        Path::new(&home)
            .join(".config")
            .join("gh")
            .join("hosts.yml"),
    )
}

fn github_cli_user() -> Option<String> {
    let text = std::fs::read_to_string(gh_hosts_path()?).ok()?;
    let mut inside_host = false;
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) {
            inside_host = line.trim_end() == "github.com:";
            continue;
        }
        if inside_host {
            let value = line.trim();
            if let Some(user) = value.strip_prefix("user:") {
                let user = user.trim().trim_matches(['"', '\'']);
                if !user.is_empty() {
                    return Some(user.to_string());
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn keyring_token(user: Option<&str>) -> Option<String> {
    let user = user.unwrap_or("");
    // Git Credential Manager holds the token that `git` itself would use, so
    // prefer it over GitHub CLI targets that may belong to an older login.
    let targets = [
        "git:https://github.com".to_string(),
        format!("gh:github.com:{user}"),
        "gh:github.com:".to_string(),
    ];
    for target in targets {
        if let Ok(entry) = keyring::Entry::new_with_target(&target, "gh:github.com", user) {
            if let Ok(password) = entry.get_password() {
                if !password.is_empty() {
                    return Some(password);
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn keyring_token(user: Option<&str>) -> Option<String> {
    let user = user.unwrap_or("");
    let entries = [
        keyring::Entry::new("gh:github.com", user).ok(),
        keyring::Entry::new("git:https://github.com", user).ok(),
    ];
    for entry in entries.into_iter().flatten() {
        if let Ok(password) = entry.get_password() {
            if !password.is_empty() {
                return Some(password);
            }
        }
    }
    None
}

#[cfg(not(any(windows, target_os = "macos")))]
fn keyring_token(_user: Option<&str>) -> Option<String> {
    None
}

fn is_http(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn resolve_token(url: &str, explicit: Option<&str>) -> Option<String> {
    if !is_http(url) {
        return None;
    }
    explicit
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .or_else(|| env::var("GH_TOKEN").ok().filter(|token| !token.is_empty()))
        .or_else(|| {
            env::var("GITHUB_TOKEN")
                .ok()
                .filter(|token| !token.is_empty())
        })
        .or_else(|| {
            if url.contains("github.com") {
                keyring_token(github_cli_user().as_deref())
            } else {
                None
            }
        })
}

fn ssh_credential(username: Option<&str>) -> std::result::Result<Cred, GitError> {
    let username = username.unwrap_or("git");
    let passphrase = env::var("VOLT_SSH_PASSPHRASE").ok();

    if let Some(path) = env::var_os("VOLT_SSH_KEY") {
        let path = PathBuf::from(path);
        return Cred::ssh_key(username, None, &path, passphrase.as_deref());
    }
    if env::var_os("SSH_AUTH_SOCK").is_some() {
        return Cred::ssh_key_from_agent(username);
    }
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"));
    if let Some(home) = home {
        let dir = Path::new(&home).join(".ssh");
        for name in ["id_ed25519", "id_rsa"] {
            let key = dir.join(name);
            if key.is_file() {
                return Cred::ssh_key(username, None, &key, passphrase.as_deref());
            }
        }
    }
    Err(GitError::from_str(
        "no SSH credential: set VOLT_SSH_KEY or start an SSH agent",
    ))
}

fn callbacks<'a>(token: Option<&'a str>, rejected: &'a Mutex<Vec<String>>) -> RemoteCallbacks<'a> {
    let mut callbacks = RemoteCallbacks::new();
    callbacks.credentials(move |_url, username_from_url, allowed| {
        if allowed.contains(CredentialType::USER_PASS_PLAINTEXT) {
            if let Some(token) = token {
                return Cred::userpass_plaintext("x-access-token", token);
            }
        }
        if allowed.contains(CredentialType::SSH_KEY) {
            return ssh_credential(username_from_url);
        }
        if allowed.contains(CredentialType::DEFAULT) {
            return Cred::default();
        }
        Err(GitError::from_str("no supported credential for remote"))
    });
    callbacks.push_update_reference(move |reference, status| {
        if let Some(status) = status {
            let mut rejected = rejected.lock().unwrap_or_else(|error| error.into_inner());
            rejected.push(format!("{reference}: {status}"));
        }
        Ok(())
    });
    callbacks
}

/// Clone full history through libgit2 into a temporary bare repository.
/// Volt imports it as usual, so packed objects never reach `git` as a process.
pub fn clone_bare(source: &str, destination: &Path, token: Option<&str>) -> Result<()> {
    let token = resolve_token(source, token);
    let rejected = Mutex::new(Vec::new());
    let callbacks = callbacks(token.as_deref(), &rejected);
    let header = token
        .as_deref()
        .map(|token| format!("Authorization: bearer {token}"));

    let mut fetch = FetchOptions::new();
    fetch.remote_callbacks(callbacks);
    if let Some(header) = header.as_deref() {
        fetch.custom_headers(&[header]);
    }

    let mut builder = RepoBuilder::new();
    builder
        .bare(true)
        .clone_local(CloneLocal::None)
        .fetch_options(fetch);
    builder
        .clone(source, destination)
        .map_err(|error| git_error("git clone", error))?;
    Ok(())
}

/// Push a branch from a Volt-exported bare repository through libgit2.
pub fn push(local: &Path, url: &str, branch: &str, token: Option<&str>) -> Result<()> {
    let token = resolve_token(url, token);
    let rejected = Mutex::new(Vec::new());
    let callbacks = callbacks(token.as_deref(), &rejected);
    let header = token
        .as_deref()
        .map(|token| format!("Authorization: bearer {token}"));

    let repo = Repository::open(local).map_err(|error| git_error("git push", error))?;
    let mut options = PushOptions::new();
    options.remote_callbacks(callbacks);
    if let Some(header) = header.as_deref() {
        options.custom_headers(&[header]);
    }

    let mut remote = repo
        .remote_anonymous(url)
        .map_err(|error| git_error("git push", error))?;
    let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
    remote
        .push(&[refspec], Some(&mut options))
        .map_err(|error| git_error("git push", error))?;

    let rejected = rejected.lock().unwrap_or_else(|error| error.into_inner());
    if !rejected.is_empty() {
        return Err(Error::Git(format!(
            "git push rejected: {}",
            rejected.join(", ")
        )));
    }
    Ok(())
}
