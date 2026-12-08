//! Content filters (`filter.<driver>.clean`, `smudge` and `process`) are
//! programs named by Git configuration, including the repository's own. Git
//! runs them whenever it converts file contents: when it compares a file whose
//! timestamp changed with the index, and when it writes files on checkout.
//!
//! Actions never let them run. They find the drivers the effective
//! configuration defines, refuse to write any path whose attributes name one,
//! and pass command-local overrides that empty every driver, so that a driver
//! configured after the check still cannot run.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::{split_nul, GitRuntime};

/// Filter drivers that name a program in the effective configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterDrivers {
    names: HashSet<String>,
}

impl FilterDrivers {
    /// Reads the drivers from every configuration scope Git would use in
    /// `root`, following includes. Reading configuration runs nothing.
    pub async fn read(
        runtime: &Arc<GitRuntime>,
        root: &Path,
        cancel: CancellationToken,
    ) -> AppResult<Self> {
        let output = runtime
            .command(root)
            .args([
                "config",
                "-z",
                "--get-regexp",
                r"^filter\..+\.(clean|smudge|process)$",
            ])
            .cancel_token(cancel)
            .run()
            .await?;
        match output.exit_code {
            // 1: no setting matched.
            Some(0) | Some(1) => Ok(Self::parse(&output.stdout)),
            _ => Err(crate::git::command::classify_failure(&output)),
        }
    }

    /// Parses `config -z` records: `<key>\n<value>\0`.
    fn parse(output: &[u8]) -> Self {
        let mut names = HashSet::new();
        for record in split_nul(output) {
            let (key, value) = match record.iter().position(|&b| b == b'\n') {
                Some(at) => (&record[..at], &record[at + 1..]),
                None => (record, &[][..]),
            };
            if value.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let key = String::from_utf8_lossy(key);
            let driver = key
                .strip_prefix("filter.")
                .and_then(|rest| rest.rsplit_once('.'))
                .map(|(driver, _)| driver);
            if let Some(driver) = driver {
                names.insert(driver.to_owned());
            }
        }
        Self { names }
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// `-c` settings that empty every driver, so no filter program runs and a
    /// required filter fails instead. Refuses names that `-c` could not
    /// spell exactly.
    pub fn overrides(&self) -> AppResult<Vec<String>> {
        let mut names: Vec<&String> = self.names.iter().collect();
        names.sort();
        let mut settings = Vec::with_capacity(names.len() * 3);
        for name in names {
            if name.contains('=') || name.chars().any(char::is_control) {
                return Err(AppError::new(
                    ErrorCode::UnsupportedRepository,
                    "A content filter in the Git configuration has a name Myostrata cannot safely disable, so this action is unavailable.",
                ));
            }
            for key in ["clean", "smudge", "process"] {
                settings.push(format!("filter.{name}.{key}="));
            }
        }
        Ok(settings)
    }

    /// The paths, out of `paths`, whose `filter` attribute names one of these
    /// drivers. Attributes come from `source` (a tree) when given, and from
    /// the index and working tree otherwise.
    pub async fn filtered_paths(
        &self,
        runtime: &Arc<GitRuntime>,
        root: &Path,
        source: Option<&str>,
        paths: &[&[u8]],
        cancel: CancellationToken,
    ) -> AppResult<Vec<String>> {
        if self.is_empty() {
            return Ok(Vec::new());
        }
        Ok(filter_attributes(runtime, root, source, paths, cancel)
            .await?
            .into_iter()
            .filter(|(_, driver)| self.contains(driver))
            .map(|(path, _)| path)
            .collect())
    }
}

/// `(path, driver)` for each of `paths` whose `filter` attribute names a
/// driver, configured or not. Attributes come from `source` (a tree) when
/// given, and from the index and working tree otherwise.
pub async fn filter_attributes(
    runtime: &Arc<GitRuntime>,
    root: &Path,
    source: Option<&str>,
    paths: &[&[u8]],
    cancel: CancellationToken,
) -> AppResult<Vec<(String, String)>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let mut input = Vec::new();
    for path in paths {
        input.extend_from_slice(path);
        input.push(0);
    }
    let mut command = runtime
        .command(root)
        .plain_paths()
        .args(["check-attr", "-z", "--stdin"]);
    if let Some(source) = source {
        command = command.arg(format!("--source={source}"));
    }
    let output = command
        .arg("filter")
        .stdin(input)
        .output_limit(256 * 1024 * 1024)
        .cancel_token(cancel)
        .run_success()
        .await?;
    // Records: path, attribute, value. `set`, `unset` and `unspecified` name
    // no driver.
    let fields: Vec<&[u8]> = split_nul(&output).collect();
    Ok(fields
        .chunks(3)
        .filter(|record| record.len() == 3)
        .filter_map(|record| {
            let driver = std::str::from_utf8(record[2]).ok()?;
            (!matches!(driver, "set" | "unset" | "unspecified")).then(|| {
                (
                    String::from_utf8_lossy(record[0]).into_owned(),
                    driver.to_owned(),
                )
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_drivers_that_name_programs() {
        let drivers = FilterDrivers::parse(
            b"filter.lfs.clean\ngit-lfs clean -- %f\0filter.lfs.process\ngit-lfs filter-process\0\
filter.a.b.smudge\nrun\0filter.off.clean\n\0filter.bare.clean\0",
        );
        assert!(drivers.contains("lfs"));
        assert!(drivers.contains("a.b"));
        assert!(!drivers.contains("off"));
        assert!(!drivers.contains("bare"));
        assert_eq!(
            drivers.overrides().unwrap()[..3],
            [
                "filter.a.b.clean=",
                "filter.a.b.smudge=",
                "filter.a.b.process="
            ]
        );
    }

    #[test]
    fn refuses_driver_names_that_cannot_be_overridden() {
        let drivers = FilterDrivers::parse(b"filter.x=y.clean\nrun\0");
        assert_eq!(
            drivers.overrides().unwrap_err().code,
            ErrorCode::UnsupportedRepository
        );
    }
}
