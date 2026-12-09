//! Serves one saved token to Git for the length of one fetch.
//!
//! The fetch runs Git with the app-owned credential helper
//! ([`super::helper`]) as its only helper, and with two environment
//! variables: the address of a private channel and a random key. The helper
//! forwards Git's request (protocol, host and path) with the key; the broker
//! answers with the token only when the request is for HTTPS to the host and
//! repository the token was saved for, and only a few times, so a redirect to
//! another host or repository gets nothing. Git's `store` and `erase` calls
//! tell whether the remote accepted the token. The channel is a named pipe
//! that refuses remote clients on Windows, or a Unix socket in a new private
//! folder, and it closes when the fetch ends. The token never appears in
//! arguments, environment variables or files.

use std::ffi::OsString;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::tokens::{TokenAccount, TokenStatus};
use super::{normalize_host, normalize_path};
use crate::error::{AppError, AppResult};

/// Address of the channel, for the helper.
pub const ENDPOINT_ENV: &str = "MYOSTRATA_CREDENTIAL_ENDPOINT";
/// Key the helper must present.
pub const KEY_ENV: &str = "MYOSTRATA_CREDENTIAL_KEY";
/// Largest request or answer on the channel.
pub const MAX_MESSAGE: usize = 16 * 1024;
/// Most answers with the token in one fetch; Git asks once per connection
/// that needs it.
const MAX_ANSWERS: u32 = 4;
/// Longest one exchange may take.
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(10);

/// Compares without stopping at the first difference.
pub(crate) fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct Serving {
    account: TokenAccount,
    secret: Zeroizing<String>,
    key: Zeroizing<String>,
    answers: u32,
    verdict: Option<TokenStatus>,
}

impl Serving {
    /// The answer to one request: credentials for an in-scope `get`, and an
    /// empty answer otherwise.
    fn answer(&mut self, request: &[u8]) -> Zeroizing<Vec<u8>> {
        let empty = || Zeroizing::new(b"\n".to_vec());
        let Ok(text) = std::str::from_utf8(request) else {
            return empty();
        };
        let mut lines = text.split('\n');
        let (Some(key), Some(action)) = (lines.next(), lines.next()) else {
            return empty();
        };
        if !same_bytes(key.as_bytes(), self.key.as_bytes()) {
            return empty();
        }
        let mut protocol = None;
        let mut host = None;
        let mut path = String::new();
        let mut password = None;
        for line in lines.take_while(|line| !line.is_empty()) {
            match line.split_once('=') {
                Some(("protocol", value)) => protocol = Some(value),
                Some(("host", value)) => host = normalize_host(value),
                Some(("path", value)) => path = normalize_path(value),
                Some(("password", value)) => password = Some(value),
                _ => {}
            }
        }
        let in_scope =
            protocol == Some("https") && host.is_some_and(|host| self.account.covers(&host, &path));
        if !in_scope {
            return empty();
        }
        let ours = |value: &str| same_bytes(value.as_bytes(), self.secret.as_bytes());
        match action {
            "get" if self.answers < MAX_ANSWERS => {
                self.answers += 1;
                let text = format!(
                    "username={}\npassword={}\n\n",
                    self.account.username,
                    self.secret.as_str()
                );
                return Zeroizing::new(text.into_bytes());
            }
            "store" if password.is_some_and(ours) => self.verdict = Some(TokenStatus::Accepted),
            "erase" if password.is_none_or(ours) => self.verdict = Some(TokenStatus::Rejected),
            _ => {}
        }
        empty()
    }
}

/// Reads one message: everything up to a blank line.
async fn read_message<S: AsyncRead + Unpin>(stream: &mut S) -> Option<Zeroizing<Vec<u8>>> {
    let mut message = Zeroizing::new(Vec::with_capacity(MAX_MESSAGE + 1024));
    let mut chunk = Zeroizing::new([0u8; 1024]);
    loop {
        let read = stream.read(&mut chunk[..]).await.ok()?;
        if read == 0 {
            break;
        }
        message.extend_from_slice(&chunk[..read]);
        if message.len() > MAX_MESSAGE {
            return None;
        }
        if message.ends_with(b"\n\n") {
            break;
        }
    }
    Some(message)
}

/// Serves one connection.
async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    serving: &mut Serving,
    stop: &CancellationToken,
) {
    let work = async {
        let request = read_message(stream).await?;
        let answer = serving.answer(&request);
        stream.write_all(&answer).await.ok()?;
        stream.flush().await.ok()?;
        // Wait until the helper closes its end, so the answer is read before
        // the channel goes away.
        let mut rest = [0u8; 64];
        while stream.read(&mut rest).await.ok()? > 0 {}
        Some(())
    };
    tokio::select! {
        () = stop.cancelled() => {}
        _ = tokio::time::timeout(EXCHANGE_TIMEOUT, work) => {}
    }
}

#[cfg(windows)]
async fn serve(
    name: String,
    mut server: tokio::net::windows::named_pipe::NamedPipeServer,
    mut serving: Serving,
    stop: CancellationToken,
) -> Option<TokenStatus> {
    use tokio::net::windows::named_pipe::ServerOptions;
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            connected = server.connect() => if connected.is_err() { break },
        }
        match ServerOptions::new()
            .reject_remote_clients(true)
            .create(&name)
        {
            Ok(next) => {
                let mut client = std::mem::replace(&mut server, next);
                exchange(&mut client, &mut serving, &stop).await;
            }
            Err(_) => {
                exchange(&mut server, &mut serving, &stop).await;
                break;
            }
        }
    }
    serving.verdict
}

#[cfg(unix)]
async fn serve(
    listener: tokio::net::UnixListener,
    mut serving: Serving,
    stop: CancellationToken,
) -> Option<TokenStatus> {
    loop {
        let accepted = tokio::select! {
            () = stop.cancelled() => break,
            accepted = listener.accept() => accepted,
        };
        let Ok((mut stream, _)) = accepted else {
            break;
        };
        exchange(&mut stream, &mut serving, &stop).await;
    }
    serving.verdict
}

/// A running channel for one token.
pub struct Broker {
    endpoint: OsString,
    key: Zeroizing<String>,
    stop: CancellationToken,
    task: Option<tokio::task::JoinHandle<Option<TokenStatus>>>,
    /// The private folder holding the socket.
    #[cfg(unix)]
    dir: std::path::PathBuf,
}

fn random_hex() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

impl Broker {
    /// Opens the channel for `account`, whose secret is `secret`.
    pub async fn start(account: TokenAccount, secret: Zeroizing<String>) -> AppResult<Self> {
        let key = Zeroizing::new(format!("{}{}", random_hex(), random_hex()));
        let stop = CancellationToken::new();
        let serving = Serving {
            account,
            secret,
            key: key.clone(),
            answers: 0,
            verdict: None,
        };
        let failure = |e: std::io::Error| AppError::io("Opening the credential channel", &e);
        #[cfg(windows)]
        {
            use tokio::net::windows::named_pipe::ServerOptions;
            let name = format!(r"\\.\pipe\myostrata-credential-{}", random_hex());
            let server = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&name)
                .map_err(failure)?;
            let task = tokio::spawn(serve(name.clone(), server, serving, stop.clone()));
            Ok(Self {
                endpoint: name.into(),
                key,
                stop,
                task: Some(task),
            })
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let base = std::env::var_os("XDG_RUNTIME_DIR")
                .map(std::path::PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(std::env::temp_dir);
            let dir = base.join(format!("myostrata-{}", &random_hex()[..16]));
            // Not recursive: fails rather than reuse a folder that exists.
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .map_err(failure)?;
            let socket = dir.join("c");
            let listener = match tokio::net::UnixListener::bind(&socket) {
                Ok(listener) => listener,
                Err(error) => {
                    let _ = std::fs::remove_dir(&dir);
                    return Err(failure(error));
                }
            };
            let task = tokio::spawn(serve(listener, serving, stop.clone()));
            Ok(Self {
                endpoint: socket.into_os_string(),
                key,
                stop,
                task: Some(task),
                dir,
            })
        }
    }

    /// Environment variables for the Git process that may call the helper.
    pub fn env(&self) -> Vec<(OsString, OsString)> {
        vec![
            (ENDPOINT_ENV.into(), self.endpoint.clone()),
            (KEY_ENV.into(), self.key.as_str().into()),
        ]
    }

    /// Closes the channel and reports whether Git said the remote accepted
    /// or rejected the token.
    pub async fn finish(mut self) -> Option<TokenStatus> {
        self.stop.cancel();
        match self.task.take() {
            Some(task) => task.await.ok().flatten(),
            None => None,
        }
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        self.stop.cancel();
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(self.dir.join("c"));
            let _ = std::fs::remove_dir(&self.dir);
        }
    }
}

#[cfg(test)]
mod tests;
