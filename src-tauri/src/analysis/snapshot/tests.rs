//! Snapshot analysis against real repositories.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::*;
use crate::analysis::architecture::RelationshipKind;
use crate::git::ObjectReader;
use crate::repository::discover;
use crate::snapshot::tree::{capture_tree, commit_tree};
use crate::snapshot::worktree::capture_worktree;
use crate::snapshot::ReadLimits;
use crate::test_support::{block_on, Fixture};

/// HEAD and working-tree snapshots of a fixture, with a content store.
fn capture(fx: &Fixture) -> (Snapshot, Snapshot, Arc<ContentStore>) {
    let runtime = fx.runtime();
    block_on(async {
        let location = discover(&runtime, &fx.root).await.unwrap();
        let reader = Arc::new(ObjectReader::new(runtime.clone(), &location.worktree_root));
        let head = fx.head();
        let tree = commit_tree(&reader, &head).await.unwrap();
        let head = capture_tree(&runtime, &fx.root, &head, &tree, CancellationToken::new())
            .await
            .unwrap();
        let (worktree, _) = capture_worktree(
            &runtime,
            &location,
            ReadLimits::default(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let store = Arc::new(ContentStore::new(
            reader,
            ReadLimits::default(),
            1024 * 1024,
        ));
        (head, worktree, store)
    })
}

fn analyze(
    cache: &Arc<AnalysisCache>,
    snapshot: &Snapshot,
    store: &Arc<ContentStore>,
) -> Arc<SnapshotAnalysis> {
    block_on(cache.analyze(snapshot, store, CancellationToken::new(), None)).unwrap()
}

fn file_index(analysis: &SnapshotAnalysis, path: &str) -> u32 {
    let index = analysis
        .architecture
        .files
        .iter()
        .position(|f| f.path == path)
        .unwrap();
    u32::try_from(index).unwrap()
}

#[test]
fn reuses_unchanged_files_and_whole_analyses() {
    let fx = Fixture::new();
    fx.write("Cargo.toml", "[package]\nname = \"demo\"\n");
    fx.write(
        "src/lib.rs",
        "mod shapes;\npub struct Canvas {\n    items: Vec<shapes::Shape>,\n}\n",
    );
    fx.write("src/shapes.rs", "pub struct Shape;\n");
    fx.write("README.md", "# demo\n");
    fx.commit_all("init");
    // The working tree edits one file and adds one that sorts first, so the
    // unchanged file is reused under a new file number.
    fx.write(
        "src/lib.rs",
        "mod a;\nmod shapes;\npub struct Canvas {\n    first: shapes::Shape,\n}\n",
    );
    fx.write("src/a.rs", "pub struct A;\n");
    let (head, worktree, store) = capture(&fx);
    let cache = Arc::new(AnalysisCache::new(AnalysisLimits::default()));

    let first = analyze(&cache, &head, &store);
    assert_eq!((first.parsed, first.reused), (2, 0));
    let paths: Vec<&str> = first
        .architecture
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(paths, ["src/lib.rs", "src/shapes.rs"]);
    assert!(first.architecture.relationships.iter().any(|r| {
        r.kind == RelationshipKind::Association
            && r.source == "src/lib.rs#struct:Canvas"
            && r.target == "src/shapes.rs#struct:Shape"
    }));
    assert!(Arc::ptr_eq(&first, &analyze(&cache, &head, &store)));

    let edited = analyze(&cache, &worktree, &store);
    assert_eq!((edited.parsed, edited.reused), (2, 1));
    assert_ne!(first.fingerprint, edited.fingerprint);
    let shapes = file_index(&edited, "src/shapes.rs");
    assert_eq!(shapes, 2);
    let shape = edited
        .architecture
        .symbols
        .iter()
        .find(|s| s.symbol.id == "src/shapes.rs#struct:Shape")
        .unwrap();
    assert!(shape.symbol.spans.iter().all(|s| s.file == shapes));
    assert!(edited
        .architecture
        .relationships
        .iter()
        .any(|r| r.label.as_deref() == Some("first")
            && r.evidence[0].span.file == file_index(&edited, "src/lib.rs")));
}

/// Waits until the background writes have stored `count` models in `dir`.
fn wait_for_entries(dir: &std::path::Path, count: usize) {
    fn entries(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir).map_or(0, |list| {
            list.flatten()
                .map(|entry| {
                    let path = entry.path();
                    if path.is_dir() {
                        entries(&path)
                    } else {
                        usize::from(path.extension().is_some_and(|e| e == "json"))
                    }
                })
                .sum()
        })
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while entries(dir) < count {
        assert!(
            std::time::Instant::now() < deadline,
            "models were not stored"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn reuses_models_kept_on_disk_by_an_earlier_session() {
    let fx = Fixture::new();
    fx.write(
        "src/lib.rs",
        "mod shapes;
pub struct Canvas {
    items: Vec<shapes::Shape>,
}
",
    );
    fx.write(
        "src/shapes.rs",
        "pub struct Shape;
",
    );
    fx.commit_all("init");
    let (head, _, store) = capture(&fx);
    let dir = tempfile::tempdir().unwrap();
    let models = dir.path().join("models");
    let session = || {
        let cache = Arc::new(AnalysisCache::new(AnalysisLimits::default()));
        cache.set_disk(Some(Arc::new(DiskCache::new(models.clone(), 64 << 20))));
        cache
    };

    let first = analyze(&session(), &head, &store);
    assert_eq!((first.parsed, first.reused), (2, 0));
    wait_for_entries(&models, 2);

    let second = analyze(&session(), &head, &store);
    assert_eq!((second.parsed, second.reused), (0, 2));
    assert_eq!(second.fingerprint, first.fingerprint);
    assert_eq!(second.architecture, first.architecture);

    // Without the disk cache, a new session extracts every file again.
    let plain = Arc::new(AnalysisCache::new(AnalysisLimits::default()));
    let third = analyze(&plain, &head, &store);
    assert_eq!((third.parsed, third.reused), (2, 0));
}

#[test]
fn reports_files_over_limits_and_undecodable_files() {
    let fx = Fixture::new();
    fx.write("ok.py", "class Ok:\n    pass\n");
    fx.write(
        "big.py",
        format!("# {}\nclass Big:\n    pass\n", "x".repeat(200)),
    );
    fx.write("latin.py", b"name = '\xe9t\xe9'\n");
    fx.commit_all("init");
    let (head, _, store) = capture(&fx);
    let cache = Arc::new(AnalysisCache::new(AnalysisLimits {
        parse_bytes: 128,
        manifest_bytes: 128,
    }));
    let analysis = analyze(&cache, &head, &store);
    let status = |path: &str| {
        analysis
            .architecture
            .files
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.status)
            .unwrap()
    };
    assert_eq!(status("ok.py"), AnalysisStatus::Complete);
    assert_eq!(status("big.py"), AnalysisStatus::TooLarge);
    assert_eq!(status("latin.py"), AnalysisStatus::NotUtf8);
    let big = file_index(&analysis, "big.py");
    assert!(analysis.architecture.diagnostics.iter().any(|d| {
        d.code == DiagnosticCode::NotAnalyzed && d.span.is_some_and(|s| s.file == big)
    }));
    assert!(!analysis
        .architecture
        .symbols
        .iter()
        .any(|s| s.symbol.name == "Big"));
}

#[test]
fn cancelled_analysis_is_not_cached() {
    let fx = Fixture::new();
    fx.write("a.ts", "export class A {}\n");
    fx.commit_all("init");
    let (head, _, store) = capture(&fx);
    let cache = Arc::new(AnalysisCache::new(AnalysisLimits::default()));
    let cancel = CancellationToken::new();
    cancel.cancel();
    let error = block_on(cache.analyze(&head, &store, cancel, None)).unwrap_err();
    assert!(error.is_cancelled());
    let analysis = analyze(&cache, &head, &store);
    assert_eq!((analysis.parsed, analysis.reused), (1, 0));
}

#[test]
fn concurrent_identical_analyses_run_once() {
    let fx = Fixture::new();
    fx.write("a.ts", "export class A {}\n");
    fx.write(
        "b.ts",
        "import { A } from \"./a\";\nexport class B extends A {}\n",
    );
    fx.commit_all("init");
    let (head, _, store) = capture(&fx);
    let cache = Arc::new(AnalysisCache::new(AnalysisLimits::default()));
    let progress_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&progress_calls);
    let sink: ProgressSink = Arc::new(move |_| {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    let (first, second) = block_on(async {
        tokio::join!(
            cache.analyze(
                &head,
                &store,
                CancellationToken::new(),
                Some(Arc::clone(&sink))
            ),
            cache.analyze(
                &head,
                &store,
                CancellationToken::new(),
                Some(Arc::clone(&sink))
            ),
        )
    });
    let (first, second) = (first.unwrap(), second.unwrap());
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(first.parsed, 2);
    assert!(progress_calls.load(Ordering::Relaxed) > 0);
    assert!(lock(&cache.in_flight).is_empty());
}

fn job(file: u32, path: &str, text: String, grammar: Grammar) -> Job {
    Job {
        file,
        path: path.to_owned(),
        bytes: Arc::from(text.into_bytes()),
        grammar,
        key: None,
    }
}

#[test]
fn deep_nesting_is_bounded_on_analysis_threads() {
    // Each pair sits just inside and just beyond the nesting limit, so the
    // inner one exercises the deepest recursion extraction ever performs.
    // (Python's own indentation scanner stops below 530 nested blocks, so
    // its case beyond the limit is an expression.)
    let rust = |n: usize| format!("{}{}", "mod m { ".repeat(n), "}".repeat(n));
    let typescript = |n: usize| format!("{}{}", "namespace n { ".repeat(n), "}".repeat(n));
    let python = |n: usize| {
        let mut text = String::new();
        for level in 0..n {
            text.push_str(&" ".repeat(level));
            text.push_str("class C:\n");
        }
        text.push_str(&" ".repeat(n));
        text.push_str("pass\n");
        text
    };
    let chain = |n: usize| format!("function f() {{ a{}(); }}\n", ".b".repeat(n));
    let jobs = vec![
        job(0, "inside.rs", rust(500), Grammar::Rust),
        job(1, "beyond.rs", rust(600), Grammar::Rust),
        job(2, "inside.ts", typescript(330), Grammar::TypeScript),
        job(3, "beyond.ts", typescript(400), Grammar::TypeScript),
        job(4, "inside.py", python(480), Grammar::Python),
        job(
            5,
            "beyond.py",
            format!("x = a{}\n", ".b".repeat(1100)),
            Grammar::Python,
        ),
        job(6, "inside.js", chain(1000), Grammar::JavaScript),
        job(7, "beyond.js", chain(1100), Grammar::JavaScript),
    ];
    let models = extract_all(&jobs, 2, &CancellationToken::new(), None).unwrap();
    let statuses: Vec<AnalysisStatus> = models.iter().map(|m| m.status).collect();
    assert_eq!(
        statuses,
        [
            AnalysisStatus::Complete,
            AnalysisStatus::TooDeep,
            AnalysisStatus::Complete,
            AnalysisStatus::TooDeep,
            AnalysisStatus::Complete,
            AnalysisStatus::TooDeep,
            AnalysisStatus::Complete,
            AnalysisStatus::TooDeep,
        ]
    );
    assert_eq!(models[0].symbols.len(), 500);
    assert_eq!(models[4].symbols.len(), 480);
    assert!(models[6].references.iter().any(|r| r.path.len() == 1001));
}

#[test]
fn lru_respects_weight_and_count() {
    let mut lru: WeightedLru<u32, u32> = WeightedLru::new(10, 3);
    lru.insert(1, 1, 4);
    lru.insert(2, 2, 4);
    assert_eq!(lru.get(&1), Some(1));
    lru.insert(3, 3, 4); // evicts 2, the least recently used
    assert_eq!(lru.get(&2), None);
    assert_eq!(lru.get(&1), Some(1));
    lru.insert(4, 4, 1);
    lru.insert(5, 5, 1); // the count limit evicts 3
    assert_eq!(lru.get(&3), None);
    lru.insert(6, 6, 50); // larger than the budget: kept alone
    assert_eq!(lru.get(&6), Some(6));
    assert_eq!(lru.entries.len(), 1);
}
