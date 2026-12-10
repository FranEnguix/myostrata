//! Reproducible performance measurements on generated repositories.
//!
//! ```text
//! cargo run --release --example bench -- [--runs N] [--fixtures DIR] [small|moderate|history|graph|all]
//! ```
//!
//! Generates deterministic repositories with `git fast-import` (once; they
//! are kept in the fixtures folder, by default `target/bench-fixtures`) and
//! times the application's own pipeline on them: opening a repository, the
//! commit history, cold and warm comparisons with their diagram, a saved
//! edit, and several comparisons of the same pair at once. Prints Markdown
//! tables for `docs/PERFORMANCE.md`. Never part of the application.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use myostrata_lib::app::session::RepoSession;
use myostrata_lib::comparison::diagram::Perspective;
use myostrata_lib::error::AppResult;
use myostrata_lib::git::executable::detect_git;
use myostrata_lib::git::{GitRuntime, ObjectId};
use myostrata_lib::repository::discover;
use myostrata_lib::revisions::{Endpoint, Selection};
use tokio_util::sync::CancellationToken;

type Outcome<T> = Result<T, String>;

fn app<T>(result: AppResult<T>) -> Outcome<T> {
    result.map_err(|e| e.message)
}

/// A generated repository.
#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    files: usize,
    commits: usize,
    /// Branches forked and merged back, and tags, along the history.
    branches: bool,
    /// Measure a saved edit (HEAD → Working tree).
    edit: bool,
}

const SPECS: [Spec; 4] = [
    Spec {
        name: "small",
        files: 50,
        commits: 200,
        branches: false,
        edit: true,
    },
    Spec {
        name: "moderate",
        files: 1_000,
        commits: 10_000,
        branches: false,
        edit: true,
    },
    Spec {
        name: "history",
        files: 20,
        commits: 100_000,
        branches: true,
        edit: false,
    },
    Spec {
        name: "graph",
        files: 3_400,
        commits: 3,
        branches: false,
        edit: false,
    },
];

const LANGUAGES: usize = 4;

/// The source of file `k`: Rust, Python, TypeScript and JavaScript in turn,
/// each declaration extending or using the one of the previous file of its
/// language. `revision` adds a comment line.
fn source(k: usize, revision: Option<usize>) -> (String, String) {
    let i = k / LANGUAGES;
    let p = i.saturating_sub(1);
    let (path, mut text, comment) = match k % LANGUAGES {
        0 => {
            let import = if i > 0 {
                format!("use crate::m{p}::S{p};\n")
            } else {
                String::new()
            };
            let param = if i > 0 { format!("S{p}") } else { "S0".into() };
            (
                format!("rs/src/m{i}.rs"),
                format!(
                    "//! Module {i}.\n{import}\n/// Value holder {i}.\npub struct S{i} {{\n    pub value: u32,\n}}\n\nimpl S{i} {{\n    /// Runs {i}.\n    pub fn run(&self) -> u32 {{\n        self.value + {i}\n    }}\n}}\n\n/// Uses the previous module.\npub fn f{i}(previous: &{param}) -> u32 {{\n    previous.run()\n}}\n"
                ),
                "//",
            )
        }
        1 => {
            let (import, base) = if i > 0 {
                (format!("from pkg.m{p} import C{p}\n\n"), format!("(C{p})"))
            } else {
                (String::new(), String::new())
            };
            (
                format!("py/pkg/m{i}.py"),
                format!(
                    "\"\"\"Module {i}.\"\"\"\n{import}\nclass C{i}{base}:\n    \"\"\"Class {i}.\"\"\"\n\n    def __init__(self, value: int) -> None:\n        self.value = value\n\n    def run(self) -> int:\n        return self.value + {i}\n\n\ndef f{i}(item: C{i}) -> int:\n    return item.run()\n"
                ),
                "#",
            )
        }
        2 => {
            let (import, base) = if i > 0 {
                (
                    format!("import {{ I{p} }} from \"./m{p}\";\n\n"),
                    format!(" extends I{p}"),
                )
            } else {
                (String::new(), String::new())
            };
            (
                format!("ts/src/m{i}.ts"),
                format!(
                    "{import}/** Interface {i}. */\nexport interface I{i}{base} {{\n  value{i}: number;\n}}\n\nexport class K{i} implements I{i} {{\n  value{i} = {i};\n}}\n\nexport function f{i}(item: I{i}): number {{\n  return item.value{i};\n}}\n"
                ),
                "//",
            )
        }
        _ => {
            let (import, base) = if i > 0 {
                (
                    format!("import {{ J{p} }} from \"./m{p}.js\";\n\n"),
                    format!(" extends J{p}"),
                )
            } else {
                (String::new(), String::new())
            };
            (
                format!("js/src/m{i}.js"),
                format!(
                    "{import}/** Class {i}. */\nexport class J{i}{base} {{\n  run() {{\n    return {i};\n  }}\n}}\n\nexport function g{i}(item) {{\n  return new J{i}().run() + item;\n}}\n"
                ),
                "//",
            )
        }
    };
    if let Some(revision) = revision {
        text.push_str(&format!("{comment} revision {revision}\n"));
    }
    (path, text)
}

/// Files that make the folders real packages.
fn package_files(files: usize) -> Vec<(String, String)> {
    let rust_modules = files.div_ceil(LANGUAGES);
    let mut lib = String::from("//! Generated crate.\n");
    for i in 0..rust_modules {
        lib.push_str(&format!("pub mod m{i};\n"));
    }
    vec![
        (
            "rs/Cargo.toml".into(),
            "[package]\nname = \"bench\"\nversion = \"0.1.0\"\nedition = \"2021\"\n".into(),
        ),
        ("rs/src/lib.rs".into(), lib),
        ("py/pkg/__init__.py".into(), String::new()),
        (
            "ts/package.json".into(),
            "{ \"name\": \"bench-ts\", \"type\": \"module\" }\n".into(),
        ),
        (
            "js/package.json".into(),
            "{ \"name\": \"bench-js\", \"type\": \"module\" }\n".into(),
        ),
    ]
}

/// Git with no system or user configuration, for generating fixtures.
fn git(dir: &Path, empty_config: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", empty_config)
        .args(["-c", "core.autocrlf=false"]);
    command
}

fn data(out: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
    writeln!(out, "data {}", bytes.len())?;
    out.write_all(bytes)?;
    out.write_all(b"\n")
}

fn commit_header(
    out: &mut impl Write,
    branch: &str,
    mark: usize,
    message: &str,
) -> std::io::Result<()> {
    // One second apart, from a fixed date: the same commits every time.
    let time = 1_700_000_000 + mark;
    writeln!(out, "commit refs/heads/{branch}\nmark :{mark}")?;
    writeln!(out, "author Bench <bench@example.invalid> {time} +0000")?;
    writeln!(out, "committer Bench <bench@example.invalid> {time} +0000")?;
    data(out, message.as_bytes())
}

/// Creates the repository of `spec` in `dir` unless it is already complete.
fn generate(spec: &Spec, dir: &Path) -> Outcome<()> {
    let done = dir.join(".bench-complete");
    if done.exists() {
        return Ok(());
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let config = dir.with_extension("gitconfig");
    std::fs::write(&config, "").map_err(|e| e.to_string())?;
    let status = git(dir, &config)
        .args(["init", "-q", "-b", "main"])
        .status();
    if !status.is_ok_and(|s| s.success()) {
        return Err("git init failed".into());
    }
    let mut child = git(dir, &config)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let mut out = std::io::BufWriter::new(stdin);
    let write = |out: &mut std::io::BufWriter<_>| -> std::io::Result<()> {
        commit_header(out, "main", 1, "Add the generated sources")?;
        for (path, text) in package_files(spec.files) {
            writeln!(out, "M 100644 inline {path}")?;
            data(out, text.as_bytes())?;
        }
        for k in 0..spec.files {
            let (path, text) = source(k, None);
            writeln!(out, "M 100644 inline {path}")?;
            data(out, text.as_bytes())?;
        }
        writeln!(out, "reset refs/tags/bench-base\nfrom :1\n")?;
        let mut mark = 1;
        let mut main_tip = 1;
        let mut branch = 0;
        while mark < spec.commits {
            if spec.branches && mark % 2_000 == 0 {
                // A feature branch of 20 commits, merged back.
                branch += 1;
                let mut first = true;
                for _ in 0..20 {
                    mark += 1;
                    commit_header(out, &format!("feature/{branch}"), mark, "Work on a feature")?;
                    if first {
                        writeln!(out, "from :{main_tip}")?;
                        first = false;
                    }
                    let (path, text) = source(branch % spec.files, Some(mark));
                    writeln!(out, "M 100644 inline {path}")?;
                    data(out, text.as_bytes())?;
                }
                let feature_tip = mark;
                mark += 1;
                commit_header(out, "main", mark, &format!("Merge feature {branch}"))?;
                writeln!(out, "from :{main_tip}\nmerge :{feature_tip}")?;
                main_tip = mark;
                continue;
            }
            mark += 1;
            commit_header(
                out,
                "main",
                mark,
                &format!("Change file {}", (mark - 2) % spec.files),
            )?;
            writeln!(out, "from :{main_tip}")?;
            let (path, text) = source((mark - 2) % spec.files, Some(mark));
            writeln!(out, "M 100644 inline {path}")?;
            data(out, text.as_bytes())?;
            main_tip = mark;
            if spec.branches && mark % 5_000 == 0 {
                writeln!(out, "reset refs/tags/v{}\nfrom :{mark}\n", mark / 5_000)?;
            }
        }
        Ok(())
    };
    write(&mut out).map_err(|e| e.to_string())?;
    drop(out);
    if !child.wait().is_ok_and(|s| s.success()) {
        return Err("git fast-import failed".into());
    }
    let status = git(dir, &config).args(["reset", "--hard", "-q"]).status();
    if !status.is_ok_and(|s| s.success()) {
        return Err("git reset failed".into());
    }
    std::fs::write(&done, "").map_err(|e| e.to_string())
}

/// The highest memory in use since the last reset, sampled every 5 ms.
struct PeakMemory {
    peak: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl PeakMemory {
    fn start() -> Self {
        let peak = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (p, s) = (peak.clone(), stop.clone());
        std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                if let Some(stats) = memory_stats::memory_stats() {
                    p.fetch_max(stats.physical_mem, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Self { peak, stop }
    }

    fn reset(&self) {
        let now = memory_stats::memory_stats().map_or(0, |s| s.physical_mem);
        self.peak.store(now, Ordering::Relaxed);
    }

    fn peak_mib(&self) -> f64 {
        self.peak.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0)
    }
}

impl Drop for PeakMemory {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Row {
    name: String,
    times: Vec<Duration>,
    peak_mib: f64,
}

fn ms(d: Duration) -> String {
    format!("{:.1}", d.as_secs_f64() * 1000.0)
}

fn print_rows(rows: &[Row]) {
    println!("| Measurement | Runs | Median ms | p95 ms | Min ms | Max ms | Peak memory MiB |");
    println!("|---|---:|---:|---:|---:|---:|---:|");
    for row in rows {
        let mut times = row.times.clone();
        times.sort();
        let n = times.len();
        let median = if n % 2 == 1 {
            times[n / 2]
        } else {
            (times[n / 2 - 1] + times[n / 2]) / 2
        };
        let p95 = times[((n as f64 * 0.95).ceil() as usize).clamp(1, n) - 1];
        println!(
            "| {} | {} | {} | {} | {} | {} | {:.0} |",
            row.name,
            n,
            ms(median),
            ms(p95),
            ms(times[0]),
            ms(times[n - 1]),
            row.peak_mib
        );
    }
}

/// Runs `body` `runs` times and records its durations and peak memory.
async fn measure<F, Fut>(name: &str, runs: usize, memory: &PeakMemory, mut body: F) -> Outcome<Row>
where
    F: FnMut(usize) -> Fut,
    Fut: std::future::Future<Output = Outcome<Duration>>,
{
    memory.reset();
    let mut times = Vec::with_capacity(runs);
    for run in 0..runs {
        times.push(body(run).await?);
    }
    Ok(Row {
        name: name.into(),
        times,
        peak_mib: memory.peak_mib(),
    })
}

async fn open(runtime: &Arc<GitRuntime>, root: &Path) -> Outcome<Arc<RepoSession>> {
    let location = app(discover(runtime, root).await)?;
    app(RepoSession::open(runtime.clone(), location).await)
}

/// Compares the session's selection and builds its combined diagram.
async fn diagram(session: &RepoSession) -> Outcome<(usize, usize)> {
    let comparison = app(session.compare_selection().await)?;
    let diagram = app(session
        .architecture(&comparison, Perspective::Combined, None)
        .await)?;
    Ok((diagram.nodes.len(), diagram.edges.len()))
}

fn base_selection(base: &ObjectId) -> Selection {
    Selection {
        a: Endpoint::Commit { id: base.clone() },
        b: Endpoint::Head,
    }
}

async fn bench(
    spec: &Spec,
    root: &Path,
    runs: usize,
    runtime: &Arc<GitRuntime>,
    memory: &PeakMemory,
) -> Outcome<()> {
    let config = root.with_extension("gitconfig");
    let output = git(root, &config)
        .args(["rev-parse", "bench-base"])
        .output()
        .map_err(|e| e.to_string())?;
    let base = ObjectId::parse(String::from_utf8_lossy(&output.stdout).trim())
        .ok_or("bench-base is not a commit")?;
    let mut rows = Vec::new();

    rows.push(
        measure("Open the repository (refs)", runs, memory, |_| async {
            let started = Instant::now();
            open(runtime, root).await?;
            Ok(started.elapsed())
        })
        .await?,
    );

    let commits = std::cell::Cell::new(0);
    rows.push(
        measure("Commit history, new session", runs, memory, |_| async {
            let session = open(runtime, root).await?;
            let started = Instant::now();
            let graph = app(session.history().await)?;
            let elapsed = started.elapsed();
            commits.set(graph.rows.len());
            Ok(elapsed)
        })
        .await?,
    );

    let size = std::cell::Cell::new((0, 0));
    let cold_runs = if spec.files > 1_000 {
        runs.min(5)
    } else {
        runs
    };
    rows.push(
        measure(
            "Comparison and diagram, cold analysis",
            cold_runs,
            memory,
            |_| async {
                let session = open(runtime, root).await?;
                app(session.set_selection(base_selection(&base)).await)?;
                let started = Instant::now();
                size.set(diagram(&session).await?);
                Ok(started.elapsed())
            },
        )
        .await?,
    );

    let warm = open(runtime, root).await?;
    app(warm.set_selection(base_selection(&base)).await)?;
    diagram(&warm).await?;
    rows.push(
        measure(
            "Comparison and diagram, warm analysis cache",
            runs,
            memory,
            |_| async {
                // A new comparison generation of the same pair, as after a refresh.
                app(warm.set_selection(base_selection(&base)).await)?;
                let started = Instant::now();
                diagram(&warm).await?;
                Ok(started.elapsed())
            },
        )
        .await?,
    );

    rows.push(
        measure(
            "Five comparisons of the same pair at once",
            cold_runs,
            memory,
            |_| async {
                let session = open(runtime, root).await?;
                let started = Instant::now();
                let mut tasks = tokio::task::JoinSet::new();
                for _ in 0..5 {
                    let session = session.clone();
                    let selection = base_selection(&base);
                    tasks.spawn(async move {
                        let comparison = app(session
                            .compare_detached(selection, CancellationToken::new())
                            .await)?;
                        app(session
                            .architecture(&comparison, Perspective::Combined, None)
                            .await)
                        .map(|_| ())
                    });
                }
                while let Some(done) = tasks.join_next().await {
                    done.map_err(|e| e.to_string())??;
                }
                Ok(started.elapsed())
            },
        )
        .await?,
    );

    if spec.edit {
        let edited = root.join(source(0, None).0);
        let original = std::fs::read(&edited).map_err(|e| e.to_string())?;
        let session = open(runtime, root).await?;
        app(session
            .set_selection(Selection {
                a: Endpoint::Head,
                b: Endpoint::WorkingTree,
            })
            .await)?;
        diagram(&session).await?;
        let row = measure(
            "Saved edit to updated diagram (after the 250 ms debounce)",
            runs,
            memory,
            |run| {
                let edited = edited.clone();
                let original = original.clone();
                let session = session.clone();
                async move {
                    let mut text = original.clone();
                    text.extend_from_slice(format!("pub fn edited{run}() {{}}\n").as_bytes());
                    std::fs::write(&edited, text).map_err(|e| e.to_string())?;
                    let started = Instant::now();
                    diagram(&session).await?;
                    Ok(started.elapsed())
                }
            },
        )
        .await;
        std::fs::write(&edited, &original).map_err(|e| e.to_string())?;
        rows.push(row?);
    }

    println!(
        "\n### {} ({} files, {} commits in history, base → HEAD: {} components, {} relationships)\n",
        spec.name,
        spec.files,
        commits.get(),
        size.get().0,
        size.get().1
    );
    print_rows(&rows);
    Ok(())
}

fn main() -> Outcome<()> {
    let mut runs = 10;
    let mut fixtures = PathBuf::from("target/bench-fixtures");
    let mut chosen = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => {
                runs = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("--runs needs a number")?
            }
            "--fixtures" => {
                fixtures = args
                    .next()
                    .map(PathBuf::from)
                    .ok_or("--fixtures needs a folder")?
            }
            "all" => chosen.extend(SPECS.iter().map(|s| s.name)),
            name if SPECS.iter().any(|s| s.name == name) => {
                chosen.push(SPECS.iter().find(|s| s.name == name).ok_or("?")?.name)
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    if chosen.is_empty() {
        chosen.extend(SPECS.iter().map(|s| s.name));
    }
    let tokio = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&fixtures).map_err(|e| e.to_string())?;
    let hooks = fixtures.join("empty-hooks");
    std::fs::create_dir_all(&hooks).map_err(|e| e.to_string())?;
    let (runtime, installation) = tokio
        .block_on(detect_git(None, hooks))
        .map_err(|e| e.message)?;
    let memory = PeakMemory::start();
    println!(
        "Git {}; {} runs; {} logical CPUs",
        installation.version_text,
        runs,
        std::thread::available_parallelism().map_or(0, |n| n.get())
    );
    for spec in SPECS.iter().filter(|s| chosen.contains(&s.name)) {
        let root = fixtures.join(spec.name);
        let started = Instant::now();
        generate(spec, &root)?;
        eprintln!(
            "{}: fixture ready in {:.1} s",
            spec.name,
            started.elapsed().as_secs_f64()
        );
        tokio.block_on(bench(spec, &root, runs, &runtime, &memory))?;
    }
    Ok(())
}
