//! GitHub-only remote reader for the lossy Git bridge.
//!
//! Volt never needs a `git` runtime: commits are resolved through the GitHub
//! REST API and the snapshot stream is read as gzip+tar. Both responses are
//! streamed, so a large repository does not get buffered in memory. Tokens are
//! supplied through the environment only and are never written to `.volt`.

use std::io::Read;

use serde_json::Value;

use crate::error::{Error, Result};

const USER_AGENT: &str = concat!("volt/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubTarget {
    pub owner: String,
    pub repo: String,
}

#[derive(Debug, Clone)]
pub struct RemoteCommit {
    pub sha: String,
    pub message: String,
    pub author: String,
    pub timestamp: i64,
    pub default_branch: String,
    pub used_ref: String,
}

fn bad(message: impl Into<String>) -> Error {
    Error::Git(message.into())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Parse `https://github.com/OWNER/REPO`, `.git` suffixes and SCP-style SSH URLs.
/// Returns `Ok(None)` for anything that is not a GitHub URL, so local paths can
/// still be handled by the ordinary `git import` path.
pub fn parse(input: &str) -> Result<Option<GitHubTarget>> {
    let text = input.trim();
    let remainder = if let Some(value) = text.strip_prefix("https://github.com/") {
        value
    } else if let Some(value) = text.strip_prefix("http://github.com/") {
        value
    } else if let Some(value) = text.strip_prefix("git@github.com:") {
        value
    } else if text.starts_with("http://")
        || text.starts_with("https://")
        || text.starts_with("git@")
        || text.starts_with("ssh://")
    {
        return Err(bad(format!("not a GitHub repository URL: {input}")));
    } else {
        return Ok(None);
    };

    let clean = remainder
        .split(['?', '#'])
        .next()
        .unwrap_or(remainder)
        .trim_end_matches('/');
    let clean = clean.strip_suffix(".git").unwrap_or(clean);
    let mut parts = clean.split('/');
    let owner = parts.next().unwrap_or("");
    let repo = parts.next().unwrap_or("");

    if parts.next().is_some() || !valid_name(owner) || !valid_name(repo) {
        return Err(bad(format!("invalid GitHub repository URL: {input}")));
    }
    Ok(Some(GitHubTarget {
        owner: owner.to_string(),
        repo: repo.to_string(),
    }))
}

fn encode_segment(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn request(url: &str, token: Option<&str>, accept: &str) -> Result<ureq::Response> {
    let mut builder = ureq::get(url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", accept);
    if let Some(token) = token {
        builder = builder.set("Authorization", &format!("Bearer {token}"));
    }
    builder.call().map_err(|error| match error {
        ureq::Error::Status(code, _) => bad(format!("GitHub HTTP {code} for {url}")),
        ureq::Error::Transport(error) => bad(format!("GitHub request failed: {error}")),
    })
}

fn api_get(url: &str, token: Option<&str>) -> Result<Value> {
    let response = request(url, token, "application/vnd.github+json, application/json")?;
    serde_json::from_reader(response.into_reader())
        .map_err(|error| bad(format!("bad GitHub JSON: {error}")))
}

fn digits(bytes: &[u8]) -> Result<i64> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(bad("invalid GitHub timestamp"));
    }
    let mut value = 0i64;
    for byte in bytes {
        value = value * 10 + i64::from(byte - b'0');
    }
    Ok(value)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let shifted = year - i64::from(month <= 2);
    let era = if shifted >= 0 { shifted } else { shifted - 399 } / 400;
    let year_of_era = shifted - era * 400;
    let shifted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Parse the RFC 3339 timestamps returned by GitHub without pulling in a date crate.
pub fn parse_timestamp(text: &str) -> Result<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return Err(bad(format!("invalid GitHub timestamp: {text}")));
    }
    let year = digits(&bytes[0..4])?;
    let month = digits(&bytes[5..7])?;
    let day = digits(&bytes[8..10])?;
    let hour = digits(&bytes[11..13])?;
    let minute = digits(&bytes[14..16])?;
    let second = digits(&bytes[17..19])?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(bad(format!("invalid GitHub timestamp: {text}")));
    }

    let mut index = 19;
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
    }
    let mut timestamp =
        days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;

    if index < bytes.len() && bytes[index] == b'Z' {
        return Ok(timestamp);
    }
    if index + 6 <= bytes.len() && matches!(bytes[index], b'+' | b'-') && bytes[index + 3] == b':' {
        let offset = digits(&bytes[index + 1..index + 3])? * 3_600
            + digits(&bytes[index + 4..index + 6])? * 60;
        if bytes[index] == b'+' {
            timestamp -= offset;
        } else {
            timestamp += offset;
        }
        return Ok(timestamp);
    }
    Err(bad(format!("invalid GitHub timestamp: {text}")))
}

/// Resolve a branch, tag, prefix or full SHA to the latest matching commit.
pub fn resolve(
    target: &GitHubTarget,
    reference: Option<&str>,
    token: Option<&str>,
) -> Result<RemoteCommit> {
    let repo_url = format!(
        "https://api.github.com/repos/{}/{}",
        target.owner, target.repo
    );
    let repo = api_get(&repo_url, token)?;
    let default_branch = repo
        .get("default_branch")
        .and_then(Value::as_str)
        .unwrap_or("main")
        .to_string();
    let used_ref = reference
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&default_branch)
        .to_string();

    let commit_url = format!("{repo_url}/commits/{}", encode_segment(&used_ref));
    let json = api_get(&commit_url, token)?;
    let sha = json
        .get("sha")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("GitHub commit response has no SHA"))?
        .to_string();
    let commit = json.get("commit").unwrap_or(&Value::Null);
    let message = commit
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let author = commit
        .get("author")
        .and_then(|value| value.get("name"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("volt")
        .to_string();
    let date = commit
        .get("committer")
        .and_then(|value| value.get("date"))
        .and_then(Value::as_str)
        .or_else(|| {
            commit
                .get("author")
                .and_then(|value| value.get("date"))
                .and_then(Value::as_str)
        })
        .unwrap_or("1970-01-01T00:00:00Z");
    let timestamp = parse_timestamp(date)?;

    Ok(RemoteCommit {
        sha,
        message,
        author,
        timestamp,
        default_branch,
        used_ref,
    })
}

/// Open the gzip+tar snapshot for a resolved SHA as a stream.
pub fn open_archive(
    target: &GitHubTarget,
    sha: &str,
    token: Option<&str>,
) -> Result<ureq::Response> {
    let url = format!(
        "https://codeload.github.com/{}/{}/tar.gz/{}",
        target.owner, target.repo, sha
    );
    request(&url, token, "application/octet-stream")
}

/// Auxiliary reader kept public so callers can wrap the response without
/// depending on `ureq` types in their own signatures.
pub fn archive_reader(response: ureq::Response) -> Box<dyn Read + Send + 'static> {
    Box::new(response.into_reader())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_urls() {
        assert_eq!(
            parse("https://github.com/ggshnikk-sudo/Volt").unwrap(),
            Some(GitHubTarget {
                owner: "ggshnikk-sudo".to_string(),
                repo: "Volt".to_string()
            })
        );
        assert_eq!(
            parse("git@github.com:owner/repo.git").unwrap(),
            Some(GitHubTarget {
                owner: "owner".to_string(),
                repo: "repo".to_string()
            })
        );
        assert_eq!(parse("C:\\work\\repo").unwrap(), None);
        assert!(parse("https://example.com/owner/repo").is_err());
    }

    #[test]
    fn parses_rfc3339_timestamps() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z").unwrap(), 0);
        assert_eq!(
            parse_timestamp("2026-11-30T10:41:42Z").unwrap(),
            1_796_035_302
        );
        assert_eq!(
            parse_timestamp("2026-11-30T13:41:42+03:00").unwrap(),
            1_796_035_302
        );
    }

    #[test]
    fn encodes_refs_with_slashes() {
        assert_eq!(encode_segment("feature/volt"), "feature%2Fvolt");
    }
}
