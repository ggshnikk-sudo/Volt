//! HTTP(S) transfer for bundle files.
//!
//! Downloads stream into a staging file and are published only after the
//! bundle has been verified by the caller. Tokens are supplied by the caller
//! from the environment and are sent only as an Authorization header; they
//! are never written into `.volt` or accepted as CLI arguments.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use ureq::Request;

use crate::error::{Error, Result};

#[derive(Debug, Default, Clone, Copy)]
pub struct TransferReport {
    pub bytes: u64,
}

fn bad(message: impl Into<String>) -> Error {
    Error::Network(message.into())
}

fn check_url(url: &str) -> Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(bad("bundle URL must use http:// or https://"));
    }
    Ok(())
}

fn authorized(request: Request, token: Option<&str>) -> Request {
    let request = request.set("User-Agent", concat!("volt/", env!("CARGO_PKG_VERSION")));
    match token {
        Some(token) => request.set("Authorization", &format!("Bearer {token}")),
        None => request,
    }
}

/// Upload a local file with PUT. The file is streamed, never buffered whole.
pub fn push(path: &Path, url: &str, token: Option<&str>) -> Result<TransferReport> {
    check_url(url)?;
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    let response = authorized(ureq::put(url), token)
        .set("Content-Type", "application/octet-stream")
        .set("Content-Length", &length.to_string())
        .send(&mut file)
        .map_err(|error| bad(format!("bundle upload failed: {error}")))?;
    if response.status() >= 400 {
        return Err(bad(format!(
            "bundle upload failed with HTTP {}",
            response.status()
        )));
    }
    Ok(TransferReport { bytes: length })
}

/// Cheap availability probe for registry entries. Network and HTTP errors are
/// reported as "unavailable" so sorting can continue; invalid URLs are too.
pub fn available(url: &str, token: Option<&str>) -> bool {
    if check_url(url).is_err() {
        return false;
    }
    match authorized(ureq::head(url), token).call() {
        Ok(response) => response.status() < 400,
        Err(ureq::Error::Status(_, _)) => false,
        Err(_) => false,
    }
}

/// Download a URL into `output` with bounded memory.
pub fn pull(url: &str, output: &Path, token: Option<&str>) -> Result<TransferReport> {
    check_url(url)?;
    let response = authorized(ureq::get(url), token)
        .set("Accept", "application/octet-stream")
        .call()
        .map_err(|error| bad(format!("bundle download failed: {error}")))?;
    if response.status() >= 400 {
        return Err(bad(format!(
            "bundle download failed with HTTP {}",
            response.status()
        )));
    }
    let mut reader = response.into_reader();
    let mut file = File::create(output)?;
    let bytes = io::copy(&mut reader, &mut file)?;
    file.flush()?;
    Ok(TransferReport { bytes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn serve_one(mut stream: std::net::TcpStream) -> io::Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut request_line = String::new();
        reader.read_line(&mut request_line)?;
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            if line == "\r\n" || line == "\n" {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
        let is_put = request_line.starts_with("PUT ");
        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            reader.read_exact(&mut body)?;
        }
        let payload = if is_put {
            b"uploaded bundle bytes".to_vec()
        } else {
            b"downloaded bundle bytes".to_vec()
        };
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        stream.write_all(header.as_bytes())?;
        stream.write_all(&payload)?;
        Ok(())
    }

    #[test]
    fn push_and_pull_stream_over_http() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/bundle", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            serve_one(stream).unwrap();
            let (stream, _) = listener.accept().unwrap();
            serve_one(stream).unwrap();
        });

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.volt");
        let destination = dir.path().join("downloaded.volt");
        fs_write(&source, b"uploaded bundle bytes");
        let sent = push(&source, &url, Some("test-token")).unwrap();
        assert_eq!(sent.bytes, source.metadata().unwrap().len());
        let received = pull(&url, &destination, Some("test-token")).unwrap();
        assert_eq!(received.bytes, 23);
        assert_eq!(fs_read(&destination), b"downloaded bundle bytes");
        server.join().unwrap();
    }

    fn fs_write(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
    }

    fn fs_read(path: &Path) -> Vec<u8> {
        std::fs::read(path).unwrap()
    }
}
