//! Git transport implemented through libgit2, with no external `git` process.
//!
//! Credentials come from the environment, an SSH agent, or the OS keyring for
//! the remote host. Nothing is passed in argv or written into `.volt`.

use std::env;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use git2::{
    build::{CloneLocal, RepoBuilder},
    Cred, CredentialType, Error as GitError, FetchOptions, PushOptions, RemoteCallbacks,
    Repository,
};

use crate::error::{Error, Result};
use crate::git_bridge::NOTES_REF;

fn git_error(action: &str, error: GitError) -> Error {
    Error::Git(format!("{action} failed: {error}"))
}

/// HTTP(S) authority details used to look up a host-specific credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HttpLocation<'a> {
    scheme: &'a str,
    host: &'a str,
    username: Option<&'a str>,
}

fn http_location(url: &str) -> Option<HttpLocation<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end)?;
    let (userinfo, host) = match authority.rsplit_once('@') {
        Some((userinfo, host)) => (Some(userinfo), host),
        None => (None, authority),
    };
    if host.is_empty() {
        return None;
    }
    let username = userinfo
        .and_then(|value| value.split(':').next())
        .filter(|value| !value.is_empty());
    Some(HttpLocation {
        scheme,
        host,
        username,
    })
}

#[cfg(windows)]
fn keyring_token(url: &str) -> Option<String> {
    let location = http_location(url)?;
    let user = location.username.unwrap_or("git");
    let targets = [
        format!("git:{}://{}", location.scheme, location.host),
        format!("{}://{}", location.scheme, location.host),
        location.host.to_string(),
    ];
    for target in targets {
        if let Ok(entry) = keyring::Entry::new_with_target(&target, location.host, user) {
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
fn keyring_token(url: &str) -> Option<String> {
    let location = http_location(url)?;
    let user = location.username.unwrap_or("git");
    let services = [
        format!("git:{}://{}", location.scheme, location.host),
        format!("{}://{}", location.scheme, location.host),
        location.host.to_string(),
    ];
    for service in services {
        if let Ok(entry) = keyring::Entry::new(&service, user) {
            if let Ok(password) = entry.get_password() {
                if !password.is_empty() {
                    return Some(password);
                }
            }
        }
    }
    None
}

#[cfg(not(any(windows, target_os = "macos")))]
fn keyring_token(_url: &str) -> Option<String> {
    None
}

fn resolve_token(url: &str, explicit: Option<&str>) -> Option<String> {
    http_location(url)?;
    explicit
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            env::var("VOLT_GIT_TOKEN")
                .ok()
                .filter(|token| !token.is_empty())
        })
        .or_else(|| keyring_token(url))
}

/// True for URL forms understood by libgit2's remote transports, not just one
/// hosting provider.
pub fn is_remote_url(source: &str) -> bool {
    if http_location(source).is_some() {
        return true;
    }
    if ["ssh://", "git://", "git+ssh://", "ssh+git://", "file://"]
        .iter()
        .any(|prefix| source.starts_with(prefix))
    {
        return true;
    }
    let Some((authority, path)) = source.split_once(':') else {
        return false;
    };
    if authority.is_empty() || path.is_empty() || authority.contains(['/', '\\']) {
        return false;
    }
    if authority.len() == 1
        && authority
            .chars()
            .next()
            .is_some_and(|value| value.is_ascii_alphabetic())
    {
        return false;
    }
    authority.contains('@')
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

fn callbacks<'a>(
    token: Option<&'a str>,
    default_username: &'a str,
    rejected: &'a Mutex<Vec<String>>,
) -> RemoteCallbacks<'a> {
    let mut callbacks = RemoteCallbacks::new();
    callbacks.credentials(move |_url, username_from_url, allowed| {
        let username = username_from_url.unwrap_or(default_username);
        if allowed.contains(CredentialType::USERNAME) {
            return Cred::username(username);
        }
        if allowed.contains(CredentialType::USER_PASS_PLAINTEXT) {
            if let Some(token) = token {
                return Cred::userpass_plaintext(username, token);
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
    let username = http_location(source)
        .and_then(|location| location.username)
        .unwrap_or("git");
    let rejected = Mutex::new(Vec::new());
    {
        let callbacks = callbacks(token.as_deref(), username, &rejected);
        let mut fetch = FetchOptions::new();
        fetch.remote_callbacks(callbacks);

        let mut builder = RepoBuilder::new();
        builder
            .bare(true)
            .clone_local(CloneLocal::None)
            .fetch_options(fetch);
        builder
            .clone(source, destination)
            .map_err(|error| git_error("git clone", error))?;
    }

    // Notes are not part of the default clone refspec. A missing sidecar is
    // normal for plain Git repositories, so a fetch failure is not fatal.
    if let Ok(repo) = Repository::open(destination) {
        if let Ok(mut remote) = repo.find_remote("origin") {
            let callbacks = callbacks(token.as_deref(), username, &rejected);
            let mut fetch = FetchOptions::new();
            fetch.remote_callbacks(callbacks);
            let refspecs = [
                format!("+{NOTES_REF}:{NOTES_REF}"),
                "+refs/tags/*:refs/tags/*".to_string(),
            ];
            let _ = remote.fetch(&refspecs, Some(&mut fetch), None);
        }
    }
    Ok(())
}

/// Push a branch from a Volt-exported bare repository through libgit2.
///
/// With `force`, the refspec starts with `+`, so libgit2 replaces a remote
/// branch that has diverged or has unrelated history.
pub fn push(local: &Path, url: &str, branch: &str, token: Option<&str>, force: bool) -> Result<()> {
    let token = resolve_token(url, token);
    let username = http_location(url)
        .and_then(|location| location.username)
        .unwrap_or("git");
    let rejected = Mutex::new(Vec::new());
    let callbacks = callbacks(token.as_deref(), username, &rejected);

    let repo = Repository::open(local).map_err(|error| git_error("git push", error))?;
    let mut options = PushOptions::new();
    options.remote_callbacks(callbacks);

    let mut remote = repo
        .remote_anonymous(url)
        .map_err(|error| git_error("git push", error))?;
    let mut refspecs = Vec::new();
    if force {
        refspecs.push(format!("+refs/heads/{branch}:refs/heads/{branch}"));
    } else {
        refspecs.push(format!("refs/heads/{branch}:refs/heads/{branch}"));
    }
    // Notes are rewritten on every export, so they are always force-pushed
    // alongside the branch. The export contains the whole ancestor history,
    // which keeps the notes tree complete.
    if repo.find_reference(NOTES_REF).is_ok() {
        refspecs.push(format!("+{NOTES_REF}:{NOTES_REF}"));
    }
    // Tags travel with the exported history. Only `--force` rewrites existing
    // remote tags; otherwise a conflicting tag makes the push fail.
    if let Ok(references) = repo.references_glob("refs/tags/*") {
        let mut tags = references
            .flatten()
            .filter_map(|reference| reference.name().ok().map(str::to_owned))
            .collect::<Vec<_>>();
        tags.sort();
        for tag in tags {
            if force {
                refspecs.push(format!("+{tag}:{tag}"));
            } else {
                refspecs.push(format!("{tag}:{tag}"));
            }
        }
    }
    let refspecs = refspecs.iter().map(String::as_str).collect::<Vec<_>>();
    remote
        .push(&refspecs, Some(&mut options))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_location_keeps_the_host_and_optional_user() {
        assert_eq!(
            http_location("https://git.example.test/team/repo.git"),
            Some(HttpLocation {
                scheme: "https",
                host: "git.example.test",
                username: None,
            })
        );
        assert_eq!(
            http_location("http://alice@git.example.test:8443/repo"),
            Some(HttpLocation {
                scheme: "http",
                host: "git.example.test:8443",
                username: Some("alice"),
            })
        );
        assert_eq!(
            http_location("https://[2001:db8::1]:8443/repo"),
            Some(HttpLocation {
                scheme: "https",
                host: "[2001:db8::1]:8443",
                username: None,
            })
        );
        assert_eq!(http_location("git@example.test:repo.git"), None);
    }

    #[test]
    fn remote_urls_are_not_limited_to_one_host() {
        for remote in [
            "https://git.example.test/team/repo.git",
            "http://10.0.0.5:8080/team/repo",
            "ssh://git@example.test/team/repo.git",
            "git://example.test/repo.git",
            "git@example.test:team/repo.git",
            "file:///tmp/repo.git",
        ] {
            assert!(is_remote_url(remote), "{remote}");
        }
        for local in ["repo.git", "./repo", "../repo", "C:\\src\\repo", "C:repo"] {
            assert!(!is_remote_url(local), "{local}");
        }
    }
}
