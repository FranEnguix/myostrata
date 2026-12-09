//! Personal access tokens saved in Myostrata.
//!
//! The token itself lives only in the operating system's secure storage
//! (Windows Credential Manager, the macOS Keychain or the Secret Service), or,
//! when the user chooses it or no secure storage exists, in memory for this
//! session. `accounts.json` in the configuration folder holds what is not
//! secret: the host and repository the token is for, the user name sent with
//! it, and whether the remote accepted it the last time.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use zeroize::Zeroizing;

use super::{https_target, normalize_host, parse_repository_scope};
use crate::error::{AppError, AppResult, ErrorCode};

const FILE_NAME: &str = "accounts.json";
const FILE_VERSION: u32 = 1;
/// Service name of the secure-storage entries.
const SERVICE: &str = "com.franenguix.myostrata";
/// Sent as the user name when none is given; hosting services identify the
/// account by the token.
pub const DEFAULT_USERNAME: &str = "x-access-token";
const MAX_TOKEN_BYTES: usize = 4096;
const MAX_USERNAME_CHARS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TokenStorage {
    /// The operating system's secure storage.
    Secure,
    /// Memory only, forgotten when Myostrata quits.
    Session,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TokenStatus {
    /// Not used for a fetch yet.
    Unused,
    /// The remote accepted it the last time it was used.
    Accepted,
    /// The remote rejected it the last time it was used: it may have expired,
    /// been revoked, or lack access.
    Rejected,
}

/// A saved token, without the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TokenAccount {
    pub id: String,
    /// Lowercase host, with a port when it is not 443.
    pub host: String,
    /// `owner/repo` the token is limited to; none means every repository on
    /// the host.
    #[ts(optional = nullable)]
    pub repository: Option<String>,
    pub username: String,
    pub storage: TokenStorage,
    pub status: TokenStatus,
    #[ts(type = "number")]
    pub saved_at_ms: u64,
    #[ts(optional = nullable, type = "number")]
    pub used_at_ms: Option<u64>,
}

impl TokenAccount {
    /// Whether this token may be sent to `host` for the repository `path`
    /// (both normalized).
    pub fn covers(&self, host: &str, path: &str) -> bool {
        self.host == host && self.repository.as_deref().is_none_or(|repo| repo == path)
    }
}

/// A token the user is saving.
pub struct NewToken {
    pub host: String,
    pub repository: String,
    pub username: String,
    pub token: Zeroizing<String>,
    pub session_only: bool,
}

/// Where token secrets are kept.
pub trait SecretStore: Send + Sync {
    /// Why secure storage cannot be used, if it cannot.
    fn unavailable(&self) -> Option<String>;
    fn set(&self, id: &str, secret: &str) -> Result<(), String>;
    fn get(&self, id: &str) -> Result<Option<Zeroizing<String>>, String>;
    fn delete(&self, id: &str) -> Result<(), String>;
}

/// The operating system's secure storage.
pub struct OsSecretStore;

fn os_entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &format!("token-{id}")).map_err(|e| e.to_string())
}

impl SecretStore for OsSecretStore {
    fn unavailable(&self) -> Option<String> {
        keyring::Entry::store_status()
            .as_ref()
            .err()
            .map(ToString::to_string)
    }

    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        os_entry(id)?
            .set_password(secret)
            .map_err(|e| e.to_string())
    }

    fn get(&self, id: &str) -> Result<Option<Zeroizing<String>>, String> {
        match os_entry(id)?.get_password() {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        match os_entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct AccountsFile {
    version: u32,
    accounts: Vec<TokenAccount>,
}

#[derive(Default)]
struct State {
    accounts: Vec<TokenAccount>,
    /// Secrets of session-only tokens, zeroed when dropped.
    session: HashMap<String, Zeroizing<String>>,
}

/// Saved tokens and their secrets.
pub struct TokenStore {
    path: PathBuf,
    secrets: Arc<dyn SecretStore>,
    state: Mutex<State>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl TokenStore {
    /// Loads the saved accounts. An unreadable file is set aside, which
    /// leaves its secure-storage entries unused but untouched.
    pub fn load(config_dir: &Path, secrets: Arc<dyn SecretStore>) -> Self {
        let path = config_dir.join(FILE_NAME);
        let accounts = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<AccountsFile>(&bytes) {
                Ok(file) if file.version == FILE_VERSION => file
                    .accounts
                    .into_iter()
                    .filter(|a| a.storage == TokenStorage::Secure)
                    .collect(),
                _ => {
                    let _ = std::fs::rename(&path, path.with_extension("json.unreadable"));
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        };
        Self {
            path,
            secrets,
            state: Mutex::new(State {
                accounts,
                session: HashMap::new(),
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Why secure storage cannot be used, if it cannot.
    pub fn secure_storage_problem(&self) -> Option<String> {
        self.secrets.unavailable()
    }

    pub fn list(&self) -> Vec<TokenAccount> {
        self.state().accounts.clone()
    }

    fn persist(&self, state: &State) -> AppResult<()> {
        let file = AccountsFile {
            version: FILE_VERSION,
            accounts: state
                .accounts
                .iter()
                .filter(|a| a.storage == TokenStorage::Secure)
                .cloned()
                .collect(),
        };
        let bytes = serde_json::to_vec_pretty(&file)
            .map_err(|e| AppError::internal(format!("Serializing accounts: {e}")))?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AppError::io("Creating the settings folder", &e))?;
        }
        crate::settings::write_atomic(&self.path, &bytes)
    }

    /// Saves a token, replacing the one saved for the same host and
    /// repository.
    pub fn save(&self, new: NewToken) -> AppResult<TokenAccount> {
        let host = normalize_host(&new.host).ok_or_else(|| {
            AppError::invalid_argument("Enter a host name such as github.com, without https://.")
        })?;
        let repository = parse_repository_scope(&new.repository)?;
        let username = match new.username.trim() {
            "" => DEFAULT_USERNAME.to_owned(),
            name if name.chars().count() <= MAX_USERNAME_CHARS
                && !name.chars().any(char::is_control) =>
            {
                name.to_owned()
            }
            _ => return Err(AppError::invalid_argument("The user name is not valid.")),
        };
        let token = Zeroizing::new(new.token.trim().to_owned());
        if token.is_empty()
            || token.len() > MAX_TOKEN_BYTES
            || token.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(AppError::invalid_argument(
                "Paste the whole token: it cannot be empty or contain spaces or line breaks.",
            ));
        }

        let mut state = self.state();
        let previous = state
            .accounts
            .iter()
            .position(|a| a.host == host && a.repository == repository);
        let id = previous.map_or_else(
            || uuid::Uuid::new_v4().simple().to_string(),
            |index| state.accounts[index].id.clone(),
        );
        let storage = if new.session_only {
            TokenStorage::Session
        } else {
            self.secrets.set(&id, &token).map_err(|details| {
                let mut error = AppError::new(
                    ErrorCode::SecureStorageUnavailable,
                    "The token could not be saved in the system's secure storage. You can keep it for this session only.",
                );
                error.details = Some(details);
                error
            })?;
            TokenStorage::Secure
        };
        let account = TokenAccount {
            id: id.clone(),
            host,
            repository,
            username,
            storage,
            status: TokenStatus::Unused,
            saved_at_ms: now_ms(),
            used_at_ms: None,
        };
        match storage {
            TokenStorage::Session => {
                state.session.insert(id.clone(), token);
                if previous.is_some_and(|i| state.accounts[i].storage == TokenStorage::Secure) {
                    let _ = self.secrets.delete(&id);
                }
            }
            TokenStorage::Secure => {
                state.session.remove(&id);
            }
        }
        match previous {
            Some(index) => state.accounts[index] = account.clone(),
            None => state.accounts.push(account.clone()),
        }
        if let Err(error) = self.persist(&state) {
            if previous.is_none() {
                state.accounts.retain(|a| a.id != id);
                state.session.remove(&id);
                if storage == TokenStorage::Secure {
                    let _ = self.secrets.delete(&id);
                }
            }
            return Err(error);
        }
        Ok(account)
    }

    /// Forgets a token: deletes its secret and its record. Credentials kept
    /// by other tools are not touched.
    pub fn remove(&self, id: &str) -> AppResult<()> {
        let mut state = self.state();
        let Some(index) = state.accounts.iter().position(|a| a.id == id) else {
            return Ok(());
        };
        if state.accounts[index].storage == TokenStorage::Secure {
            self.secrets.delete(id).map_err(|details| {
                let mut error = AppError::new(
                    ErrorCode::SecureStorageUnavailable,
                    "The token could not be deleted from the system's secure storage.",
                );
                error.details = Some(details);
                error
            })?;
        }
        state.session.remove(id);
        state.accounts.remove(index);
        self.persist(&state)
    }

    /// The token to use for `url`: one saved for its repository, otherwise
    /// one saved for its whole host. Only HTTPS URLs have one.
    pub fn matching(&self, url: &str) -> Option<TokenAccount> {
        let target = https_target(url)?;
        let state = self.state();
        let covering = || {
            state
                .accounts
                .iter()
                .filter(|a| a.covers(&target.host, &target.path))
        };
        covering()
            .find(|a| a.repository.is_some())
            .or_else(|| covering().next())
            .cloned()
    }

    /// The secret of `account`.
    pub fn secret(&self, account: &TokenAccount) -> AppResult<Zeroizing<String>> {
        let missing = || {
            AppError::new(
                ErrorCode::AuthenticationRequired,
                format!(
                    "The token saved for {} is no longer available. Save it again in Settings → Accounts.",
                    account.host
                ),
            )
        };
        match account.storage {
            TokenStorage::Session => self
                .state()
                .session
                .get(&account.id)
                .cloned()
                .ok_or_else(missing),
            TokenStorage::Secure => match self.secrets.get(&account.id) {
                Ok(Some(secret)) => Ok(secret),
                Ok(None) => Err(missing()),
                Err(details) => {
                    let mut error = AppError::new(
                        ErrorCode::SecureStorageUnavailable,
                        "The token could not be read from the system's secure storage.",
                    );
                    error.details = Some(details);
                    Err(error)
                }
            },
        }
    }

    /// Records whether the remote accepted the token.
    pub fn record(&self, id: &str, status: TokenStatus) {
        let mut state = self.state();
        let Some(account) = state.accounts.iter_mut().find(|a| a.id == id) else {
            return;
        };
        account.status = status;
        account.used_at_ms = Some(now_ms());
        let _ = self.persist(&state);
    }
}

#[cfg(test)]
pub(crate) mod tests;
