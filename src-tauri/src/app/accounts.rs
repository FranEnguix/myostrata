//! IPC commands for Settings → Accounts: tokens saved in Myostrata, and
//! sign-in through the user's own Git setup.

use serde::Serialize;
use tauri::{State, Window};
use tokio_util::sync::CancellationToken;
use ts_rs::TS;
use zeroize::Zeroizing;

use super::commands::require_main;
use super::AppState;
use crate::auth::gcm::{self, SignInSetup};
use crate::auth::tokens::{NewToken, TokenAccount};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AccountsDto {
    pub tokens: Vec<TokenAccount>,
    /// Why tokens can only be kept for this session, if they can.
    #[ts(optional = nullable)]
    pub secure_storage_problem: Option<String>,
}

/// Runs `job`, which may wait for secure storage, off the async threads.
async fn blocking<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> AppResult<T> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|_| AppError::internal("Secure storage did not answer."))
}

/// Saved tokens and whether secure storage can be used. Reads no secret.
#[tauri::command]
pub async fn get_accounts(window: Window, state: State<'_, AppState>) -> AppResult<AccountsDto> {
    require_main(&window)?;
    let tokens = state.tokens.clone();
    blocking(move || AccountsDto {
        secure_storage_problem: tokens.secure_storage_problem(),
        tokens: tokens.list(),
    })
    .await
}

/// Saves a personal access token for a host, or for one repository on it.
#[tauri::command]
pub async fn save_token(
    window: Window,
    state: State<'_, AppState>,
    host: String,
    repository: String,
    username: String,
    token: String,
    session_only: bool,
) -> AppResult<TokenAccount> {
    require_main(&window)?;
    let new = NewToken {
        host,
        repository,
        username,
        token: Zeroizing::new(token),
        session_only,
    };
    let tokens = state.tokens.clone();
    blocking(move || tokens.save(new)).await?
}

/// Forgets a saved token. Credentials of other tools are not touched.
#[tauri::command]
pub async fn remove_token(window: Window, state: State<'_, AppState>, id: String) -> AppResult<()> {
    require_main(&window)?;
    let tokens = state.tokens.clone();
    blocking(move || tokens.remove(&id)).await?
}

/// What the user's Git setup provides for signing in. Local only; runs when
/// the user opens Accounts, never at startup.
#[tauri::command]
pub async fn detect_sign_in(window: Window, state: State<'_, AppState>) -> AppResult<SignInSetup> {
    require_main(&window)?;
    let runtime = state.runtime().await?;
    gcm::detect(&runtime, &CancellationToken::new()).await
}

/// Signs in to GitHub.com in the system browser through Git Credential
/// Manager, or again as `account`. Cancellable with `cancel_sign_in`.
#[tauri::command]
pub async fn sign_in_with_browser(
    window: Window,
    state: State<'_, AppState>,
    account: Option<String>,
) -> AppResult<Vec<String>> {
    require_main(&window)?;
    let runtime = state.runtime().await?;
    let cancel = CancellationToken::new();
    let _slot = state
        .sign_in
        .begin(cancel.clone(), "A sign-in is already in progress.")?;
    gcm::sign_in(&runtime, account.as_deref(), &cancel).await
}

/// Stops waiting for a browser sign-in.
#[tauri::command]
pub async fn cancel_sign_in(window: Window, state: State<'_, AppState>) -> AppResult<()> {
    require_main(&window)?;
    state.sign_in.cancel();
    Ok(())
}

/// Removes an account from Git Credential Manager, which signs it out of
/// every tool that uses GCM. Only on the user's explicit request.
#[tauri::command]
pub async fn sign_out_of_credential_manager(
    window: Window,
    state: State<'_, AppState>,
    account: String,
) -> AppResult<Vec<String>> {
    require_main(&window)?;
    let runtime = state.runtime().await?;
    gcm::sign_out(&runtime, &account, &CancellationToken::new()).await
}
