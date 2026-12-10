# Performance

Measured on generated repositories with the application's own code, in a
release build. The targets are engineering goals, not promises; where a goal
is not met, the gap and its reason are recorded here.

## How to reproduce

```sh
npm run bench -- --runs 10 all      # backend: repositories, history, comparisons
npm run bench:layout                # interface: diagram layout (ELK), apart from the rest
```

`npm run bench` runs `src-tauri/examples/bench.rs`. It generates each fixture
once with `git fast-import` into `target/bench-fixtures` (deterministic
contents, authors and dates, no user configuration) and times the same
session code the application uses: opening a repository, the commit history,
comparing two revisions and building the combined diagram, a saved edit, and
several comparisons of one pair at once. It prints the tables below.
`npm run bench:layout` runs `src/features/architecture/layout.bench.test.ts`
(skipped in the ordinary test run) and appends its rows to
`target/bench-layout.md`. Neither is part of the application.

### Fixtures

| Fixture | Files | Commits | Base → HEAD diagram |
|---|---:|---:|---|
| small | 50 | 200 | 164 components, 142 relationships |
| moderate | 1,000 (typical file under 1 KiB) | 10,000 | 3,252 components, 2,993 relationships |
| history | 20 | 100,000, with 50 merged feature branches and 20 tags | 67 components |
| graph | 3,400 | 3 | 11,052 components, 10,193 relationships |

Sources are Rust, Python, TypeScript and JavaScript in turn; each file
declares a type that extends or uses one in the previous file of its
language, and each later commit changes one file. Base is the first commit,
so in `moderate` every file differs between A and B.

### Terms

- **Cold analysis**: a new session, so no analysis, snapshot or content is
  cached in memory and the disk cache is not used. The operating system's
  file cache is warm (the fixtures were just read); a cold operating-system
  cache was not measured.
- **Warm analysis cache**: the same session compares the same pair again as
  a new comparison generation, as after a refresh.
- **Saved edit**: in a session showing `HEAD → Working tree`, one source file
  is rewritten and the comparison and diagram are rebuilt. The live-update
  debounce (`live::DEBOUNCE`, 250 ms) comes before this and is not included.
- **Peak memory**: the highest working set of the benchmark process while a
  measurement ran, sampled every 5 ms. Memory kept from earlier measurements
  of the same fixture is included.
- Times are wall-clock medians and 95th percentiles over 10 runs (5 for the
  cold comparisons of `graph`).

## Environment (2026-12-10)

| | |
|---|---|
| CPU | 13th Gen Intel Core i7-13650HX, 14 cores, 20 logical processors |
| Memory | 32 GiB |
| Storage | NVMe SSD (WD PC SN560) |
| System | Windows 11 Pro 10.0.26300 |
| Git | 2.56.1.windows.2 |
| Rust | 1.100.1, release profile (LTO, one codegen unit) |
| Node.js | 26.14.0 (layout, in the test runner: ELK as in the application's worker) |

## Backend results

### small

| Measurement | Median ms | p95 ms | Peak memory MiB |
|---|---:|---:|---:|
| Open the repository (refs) | 133 | 156 | 6 |
| Commit history, new session | 30 | 38 | 7 |
| Comparison and diagram, cold analysis | 127 | 142 | 11 |
| Comparison and diagram, warm analysis cache | 53 | 73 | 14 |
| Five comparisons of the same pair at once | 129 | 139 | 19 |
| Saved edit to updated diagram | 114 | 223 | 23 |

### moderate

| Measurement | Median ms | p95 ms | Peak memory MiB |
|---|---:|---:|---:|
| Open the repository (refs) | 136 | 171 | 16 |
| Commit history, new session | 75 | 85 | 19 |
| Comparison and diagram, cold analysis | 360 | 404 | 46 |
| Comparison and diagram, warm analysis cache | 67 | 76 | 80 |
| Five comparisons of the same pair at once | 405 | 448 | 132 |
| Saved edit to updated diagram | 213 | 239 | 181 |

### history

| Measurement | Median ms | p95 ms | Peak memory MiB |
|---|---:|---:|---:|
| Open the repository (refs) | 139 | 173 | 28 |
| Commit history, new session (100,000 commits) | 541 | 573 | 60 |
| Comparison and diagram, cold analysis | 129 | 143 | 48 |
| Comparison and diagram, warm analysis cache | 63 | 253 | 25 |
| Five comparisons of the same pair at once | 133 | 171 | 26 |

### graph

| Measurement | Median ms | p95 ms | Peak memory MiB |
|---|---:|---:|---:|
| Open the repository (refs) | 135 | 180 | 26 |
| Commit history, new session | 27 | 67 | 26 |
| Comparison and diagram, cold analysis (11,052 components) | 617 | 695 | 115 |
| Comparison and diagram, warm analysis cache | 100 | 135 | 219 |
| Five comparisons of the same pair at once | 660 | 696 | 369 |

Opening a repository costs about 130 ms everywhere: it is dominated by
starting Git processes (discovery and reading refs), which is slow on
Windows.

## Layout results

Layout runs in a worker in the application, so the interface stays
responsive and a newer layout stops an older one; these are the times until
the diagram can be drawn.

| Diagram | Boxes | Median | Max |
|---|---|---:|---:|
| 250 classes, all groups open | 250 boxes, 465 relationships | 579 ms | 902 ms |
| 1,000 classes, all groups open | 1,000 boxes, 1,890 relationships | 2.32 s | 2.39 s |
| 3,000 classes, all groups open | 3,000 boxes, 5,690 relationships | 12.5 s | 12.6 s |
| 10,000 classes, initial grouping | 100 boxes | 166 ms | 182 ms |

For the 10,000-class diagram, choosing the groups to collapse takes about
10 ms, the visible graph 5 ms and the layout 140 ms.

## Against the targets

| Target | Result |
|---|---|
| Visual acknowledgement under 100 ms p95 | Not measured yet: needs the real WebView; manual measurement pending. |
| Warm comparison on `moderate` under 300 ms p95 | Met for the backend (76 ms p95). With layout: met when groups start collapsed (a grouped view lays out in about 150 ms); a view opened to 1,000 boxes adds about 2.3 s. |
| Saved edit under 1 s p95, debounce included | Met for a grouped view: 250 ms debounce + 239 ms + about 150 ms layout. With 1,000 open boxes the layout makes it about 2.8 s. |
| Pan and zoom at about 60 FPS on `moderate` | Not measured yet: needs frame timings in the real WebView; manual measurement pending. |
| First history page under 1 s warm, 2 s cold on 100,000 commits | 573 ms p95 for the whole graph in a new session (the page is cut from it). A cold operating-system cache was not measured. |
| Large project without freeze or running out of memory | 11,052 components analyzed cold in 695 ms p95 with 115 MiB peak; the initial grouped view lays out in under 200 ms. Opening every group of 3,000 boxes takes 12.5 s of layout in the worker. |
| At least 5 comparison windows without duplicated parsing | Five comparisons of one pair cost 1.1 times one (448 ms against 404 ms p95 on `moderate`): analyses, commit snapshots and file comparisons are shared, and `app::tests::concurrent_comparisons_of_the_same_commits_share_their_snapshots_and_files` checks it. |
| Bounded caches and memory | Eviction and bounds are tested: `analysis::disk_cache::tests::evicts_the_least_recently_used_entries_past_the_limit`, `snapshot::content::tests::{evicts_least_recently_used_within_budget, ignores_entries_larger_than_budget}`, `analysis::snapshot::tests::lru_respects_weight_and_count`, `comparison::diagram::tests::unchanged_member_rows_are_left_out_first_when_over_budget`. |

## Changes made from these measurements

- **Shared comparisons.** Five comparisons of the same pair at once first
  took 1.2 s on `moderate`, three times one comparison: each captured the
  same commit trees and counted the same changed lines again. Commit
  snapshots and the file comparison of a commit pair are now computed once
  and shared by concurrent callers (analysis already was).
- **Model order only for smaller diagrams.** With ELK's model-order crossing
  minimization, 1,000 open boxes took about 20 s and 3,000 over 10 minutes.
  The order of the source is now kept up to 400 boxes
  (`MODEL_ORDER_LIMIT`), where it costs nothing measurable, and left to
  ELK above, still deterministic.

## Gaps

- Layout grows faster than linearly: about 2.3 s for 1,000 open boxes and
  12.5 s for 3,000 on this machine, more on slower ones. The visible budget
  (1,000 boxes) and the initial grouping keep ordinary views small.
- Visual acknowledgement and frame timings still need measuring in the
  application on each platform.
- Measurements here are from one Windows machine; macOS and Linux runs are
  pending.
