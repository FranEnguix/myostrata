use super::*;

/// Secure storage in memory, optionally failing like a locked or missing
/// keychain.
#[derive(Default)]
pub(crate) struct MemoryStore {
    pub(crate) entries: Mutex<HashMap<String, String>>,
    pub(crate) broken: bool,
}

impl SecretStore for MemoryStore {
    fn unavailable(&self) -> Option<String> {
        self.broken.then(|| "no secure storage".to_owned())
    }

    fn set(&self, id: &str, secret: &str) -> Result<(), String> {
        if self.broken {
            return Err("no secure storage".into());
        }
        self.entries
            .lock()
            .unwrap()
            .insert(id.into(), secret.into());
        Ok(())
    }

    fn get(&self, id: &str) -> Result<Option<Zeroizing<String>>, String> {
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .map(Zeroizing::new))
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        self.entries.lock().unwrap().remove(id);
        Ok(())
    }
}

fn token(host: &str, repository: &str, secret: &str) -> NewToken {
    NewToken {
        host: host.into(),
        repository: repository.into(),
        username: String::new(),
        token: Zeroizing::new(secret.into()),
        session_only: false,
    }
}

#[test]
fn keeps_secrets_out_of_the_accounts_file() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let store = TokenStore::load(dir.path(), secrets.clone());
    let account = store
        .save(token("GitHub.com", "Octo/Repo.git", " github_pat_SECRET1 "))
        .unwrap();
    assert_eq!(account.host, "github.com");
    assert_eq!(account.repository.as_deref(), Some("octo/repo"));
    assert_eq!(account.username, DEFAULT_USERNAME);
    assert_eq!(account.storage, TokenStorage::Secure);
    assert_eq!(*store.secret(&account).unwrap(), "github_pat_SECRET1");

    let file = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
    assert!(file.contains("octo/repo"));
    assert!(!file.contains("SECRET"), "{file}");

    // Reloaded from disk, with the secret still in secure storage.
    let reloaded = TokenStore::load(dir.path(), secrets.clone());
    assert_eq!(reloaded.list(), std::slice::from_ref(&account));
    assert_eq!(*reloaded.secret(&account).unwrap(), "github_pat_SECRET1");

    reloaded.remove(&account.id).unwrap();
    assert!(reloaded.list().is_empty());
    assert!(secrets.entries.lock().unwrap().is_empty());
}

#[test]
fn replaces_the_token_saved_for_the_same_scope() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let store = TokenStore::load(dir.path(), secrets.clone());
    let first = store.save(token("github.com", "", "one")).unwrap();
    store.record(&first.id, TokenStatus::Rejected);
    let second = store.save(token("github.com", "", "two")).unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(second.status, TokenStatus::Unused);
    assert_eq!(store.list().len(), 1);
    assert_eq!(*store.secret(&second).unwrap(), "two");
}

#[test]
fn matches_only_the_host_and_repository_a_token_was_saved_for() {
    let dir = tempfile::tempdir().unwrap();
    let store = TokenStore::load(dir.path(), Arc::new(MemoryStore::default()));
    let host_wide = store.save(token("github.com", "", "a")).unwrap();
    let repo = store.save(token("github.com", "octo/repo", "b")).unwrap();
    let id = |url: &str| store.matching(url).map(|a| a.id);
    assert_eq!(
        id("https://github.com/Octo/Repo.git"),
        Some(repo.id.clone())
    );
    assert_eq!(
        id("https://github.com/octo/other"),
        Some(host_wide.id.clone())
    );
    assert_eq!(id("https://gitlab.com/octo/repo"), None);
    assert_eq!(id("https://github.com.evil.example/octo/repo"), None);
    assert_eq!(id("http://github.com/octo/repo"), None);
    assert_eq!(id("git@github.com:octo/repo.git"), None);

    store.remove(&host_wide.id).unwrap();
    assert_eq!(id("https://github.com/octo/other"), None);
}

#[test]
fn keeps_session_tokens_in_memory_only() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore {
        broken: true,
        ..MemoryStore::default()
    });
    let store = TokenStore::load(dir.path(), secrets.clone());
    assert!(store.secure_storage_problem().is_some());
    let error = store.save(token("github.com", "", "s3cret")).unwrap_err();
    assert_eq!(error.code, ErrorCode::SecureStorageUnavailable);
    assert!(store.list().is_empty());

    let mut session = token("github.com", "", "s3cret");
    session.session_only = true;
    let account = store.save(session).unwrap();
    assert_eq!(account.storage, TokenStorage::Session);
    assert_eq!(*store.secret(&account).unwrap(), "s3cret");
    let file = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
    assert!(!file.contains("github.com"), "{file}");
    assert!(TokenStore::load(dir.path(), secrets).list().is_empty());
}

#[test]
fn refuses_invalid_input() {
    let dir = tempfile::tempdir().unwrap();
    let store = TokenStore::load(dir.path(), Arc::new(MemoryStore::default()));
    for (host, repository, secret) in [
        ("https://github.com", "", "t"),
        ("github.com/octo", "", "t"),
        ("", "", "t"),
        ("github.com", "../x", "t"),
        ("github.com", "", ""),
        ("github.com", "", "two words"),
        ("github.com", "", "line\nbreak"),
    ] {
        let error = store.save(token(host, repository, secret)).unwrap_err();
        assert_eq!(
            error.code,
            ErrorCode::InvalidArgument,
            "{host} {repository}"
        );
    }
    let mut named = token("github.com", "", "t");
    named.username = "a\nb".into();
    assert!(store.save(named).is_err());
    assert!(store.list().is_empty());
}

#[test]
fn sets_an_unreadable_file_aside() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE_NAME), "{ not json").unwrap();
    let store = TokenStore::load(dir.path(), Arc::new(MemoryStore::default()));
    assert!(store.list().is_empty());
    assert!(dir.path().join("accounts.json.unreadable").exists());
}
