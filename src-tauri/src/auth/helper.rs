//! The app-owned Git credential helper.
//!
//! During a fetch that uses a saved token, Git runs the Myostrata executable
//! as `myostrata git-credential <get|store|erase>` with its request on
//! standard input. The helper forwards the request to the running
//! application over the channel named in its environment ([`super::broker`])
//! and, for `get`, prints the answer. It never reads secure storage, never
//! stores anything, and does nothing without a channel. Started any other
//! way, the executable runs the application.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

use zeroize::Zeroizing;

use super::broker::{ENDPOINT_ENV, KEY_ENV, MAX_MESSAGE};

/// First argument that selects the helper.
pub const HELPER_ARG: &str = "git-credential";

/// Runs the helper when the process was started as one and returns its exit
/// code; `None` means the application should start.
pub fn run_if_requested() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != HELPER_ARG {
        return None;
    }
    let action = args
        .next()
        .and_then(|a| a.into_string().ok())
        .unwrap_or_default();
    if let (Some(endpoint), Ok(key)) = (std::env::var_os(ENDPOINT_ENV), std::env::var(KEY_ENV)) {
        let key = Zeroizing::new(key);
        // Errors leave Git without a credential, which it reports itself.
        let _ = run(
            &endpoint,
            &key,
            &action,
            &mut io::stdin().lock(),
            &mut io::stdout().lock(),
        );
    }
    Some(0)
}

/// Forwards one request from Git and writes the answer for `get`.
pub(crate) fn run(
    endpoint: &OsStr,
    key: &str,
    action: &str,
    input: &mut impl Read,
    output: &mut impl Write,
) -> io::Result<()> {
    if !matches!(action, "get" | "store" | "erase") {
        return Ok(());
    }
    let mut request = Zeroizing::new(Vec::with_capacity(MAX_MESSAGE + 1));
    input
        .take(u64::try_from(MAX_MESSAGE).unwrap_or(u64::MAX))
        .read_to_end(&mut request)?;
    let text = std::str::from_utf8(&request)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "request is not UTF-8"))?;
    let mut message = Zeroizing::new(Vec::with_capacity(
        key.len() + action.len() + text.len() + 8,
    ));
    for part in [key, action] {
        message.extend_from_slice(part.as_bytes());
        message.push(b'\n');
    }
    for line in text.lines().filter(|line| line.contains('=')) {
        message.extend_from_slice(line.as_bytes());
        message.push(b'\n');
    }
    message.push(b'\n');
    let answer = exchange(endpoint, &message)?;
    if action == "get" {
        output.write_all(&answer)?;
        output.flush()?;
    }
    Ok(())
}

/// Sends `message` and reads the answer, up to its blank line.
fn exchange(endpoint: &OsStr, message: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut stream = connect(endpoint)?;
    stream.write_all(message)?;
    stream.flush()?;
    let mut answer = Zeroizing::new(Vec::with_capacity(MAX_MESSAGE + 1024));
    let mut chunk = Zeroizing::new([0u8; 1024]);
    loop {
        let read = stream.read(&mut chunk[..])?;
        if read == 0 {
            // The channel closed before a whole answer, for example because
            // the fetch ended: nothing of it is passed on.
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the channel closed before answering",
            ));
        }
        answer.extend_from_slice(&chunk[..read]);
        if answer.len() > MAX_MESSAGE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "answer too long",
            ));
        }
        if answer.as_slice() == b"\n" || answer.ends_with(b"\n\n") {
            return Ok(answer);
        }
    }
}

#[cfg(windows)]
fn connect(endpoint: &OsStr) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    /// The pipe's other instance is busy; another one is being created.
    const ERROR_PIPE_BUSY: i32 = 231;
    /// The server may only identify, never impersonate, this process.
    const SECURITY_IDENTIFICATION: u32 = 1 << 16;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(endpoint)
        {
            Ok(pipe) => return Ok(pipe),
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY)
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
fn connect(endpoint: &OsStr) -> io::Result<std::os::unix::net::UnixStream> {
    let stream = std::os::unix::net::UnixStream::connect(endpoint)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    Ok(stream)
}

/// The `-c` setting that makes `executable` Git's credential helper. Git
/// runs helpers through its shell, so the path is single-quoted.
pub fn helper_setting(executable: &Path) -> Option<String> {
    let path = executable.to_str()?;
    #[cfg(windows)]
    let path = match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    }
    .replace('\\', "/");
    if path.contains(['\n', '\r', '\0']) {
        return None;
    }
    let quoted = path.replace('\'', r"'\''");
    Some(format!("credential.helper=!'{quoted}' {HELPER_ARG}"))
}

#[cfg(test)]
mod tests;
