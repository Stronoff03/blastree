//! Performance benchmark (SPEC §11.2, §12.7): parse + diff + call graph of a
//! synthetic repository of 100 and 500 files, 5% of them changed. The target
//! is under 2 seconds for 500 files on a 4 vCPU `ubuntu-latest` runner.
//!
//! Run with `cargo bench -p blastree-engine`. The same pipeline as
//! `blastree analyze` runs, minus git: the unchanged head files are parsed
//! for the call graph, the changed files are parsed on both sides, diffed and
//! classified, and the blast radius and risk are computed.

use std::{collections::BTreeMap, hint::black_box, time::Duration};

use blastree_engine::{Context, FileInput, Settings, analyze, parse_unchanged};
use blastree_report::RevisionInfo;
use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};

/// Every `CHANGE_EVERY`th file is changed.
const CHANGE_EVERY: usize = 20;
/// Every `PYTHON_EVERY`th file is Python, the rest TypeScript.
const PYTHON_EVERY: usize = 4;
const FUNCTIONS: usize = 8;

struct Repo {
    /// Path -> (base, head) contents.
    files: Vec<(String, String, String)>,
    project_files: BTreeMap<String, String>,
}

fn is_python(i: usize) -> bool {
    i % PYTHON_EVERY == PYTHON_EVERY - 1
}

fn path(i: usize) -> String {
    if is_python(i) {
        format!("pkg/mod_{i}.py")
    } else {
        format!("src/mod_{i}.ts")
    }
}

/// Earlier modules of the same language that module `i` imports.
fn imports(i: usize) -> Vec<usize> {
    [1, 7, 13]
        .iter()
        .filter_map(|d| i.checked_sub(*d * PYTHON_EVERY))
        .collect()
}

fn typescript(i: usize, changed: bool) -> String {
    let mut s = String::new();
    for j in imports(i) {
        s.push_str(&format!(
            "import {{ f{j}_0, Model{j} }} from \"./mod_{j}\";\n"
        ));
    }
    s.push('\n');
    for k in 0..FUNCTIONS {
        let limit = if changed && k == 2 { ">=" } else { ">" };
        let extra = if changed && k == 5 {
            "  total = Math.max(total, 0);\n"
        } else {
            ""
        };
        let call = imports(i)
            .first()
            .map_or("x".to_string(), |j| format!("f{j}_0(x)"));
        s.push_str(&format!(
            "export function f{i}_{k}(x: number, factor = {k}): number {{\n  \
             let total = 0;\n  \
             for (const item of [x, x * 2, x * 3]) {{\n    \
             if (item {limit} {k}) {{\n      total += item * factor;\n    }} else {{\n      total -= {k};\n    }}\n  }}\n\
             {extra}  return total + {call};\n}}\n\n"
        ));
    }
    let base = imports(i)
        .first()
        .map_or(String::new(), |j| format!(" extends Model{j}"));
    s.push_str(&format!(
        "export class Model{i}{base} {{\n  \
         private values: number[] = [];\n\n  \
         add(value: number): this {{\n    this.values.push(f{i}_1(value));\n    return this;\n  }}\n\n  \
         total(): number {{\n    return this.values.reduce((a, b) => a + b, 0);\n  }}\n\n  \
         describe(): string {{\n    return `model {i}: ${{this.total()}}`;\n  }}\n}}\n"
    ));
    s
}

fn python(i: usize, changed: bool) -> String {
    let mut s = String::new();
    for j in imports(i) {
        s.push_str(&format!("from pkg.mod_{j} import f{j}_0, Model{j}\n"));
    }
    s.push('\n');
    for k in 0..FUNCTIONS {
        let limit = if changed && k == 2 { ">=" } else { ">" };
        let extra = if changed && k == 5 {
            "    total = max(total, 0)\n"
        } else {
            ""
        };
        let call = imports(i)
            .first()
            .map_or("x".to_string(), |j| format!("f{j}_0(x)"));
        s.push_str(&format!(
            "\n\ndef f{i}_{k}(x, factor={k}):\n    \
             total = 0\n    \
             for item in (x, x * 2, x * 3):\n        \
             if item {limit} {k}:\n            total += item * factor\n        else:\n            total -= {k}\n\
             {extra}    return total + {call}\n"
        ));
    }
    let base = imports(i)
        .first()
        .map_or(String::new(), |j| format!("(Model{j})"));
    s.push_str(&format!(
        "\n\nclass Model{i}{base}:\n    \
         def __init__(self):\n        self.values = []\n\n    \
         def add(self, value):\n        self.values.append(f{i}_1(value))\n        return self\n\n    \
         def total(self):\n        return sum(self.values)\n"
    ));
    s
}

fn repo(n: usize) -> Repo {
    let files = (0..n)
        .map(|i| {
            let changed = i % CHANGE_EVERY == CHANGE_EVERY - 1;
            let source = |changed| {
                if is_python(i) {
                    python(i, changed)
                } else {
                    typescript(i, changed)
                }
            };
            (path(i), source(false), source(changed))
        })
        .collect();
    let mut project_files = BTreeMap::new();
    project_files.insert(
        "package.json".to_string(),
        r#"{ "name": "bench", "main": "dist/mod_0.js" }"#.to_string(),
    );
    Repo {
        files,
        project_files,
    }
}

/// The whole pipeline, as `blastree analyze` runs it after reading git.
fn run(repo: &Repo, settings: &Settings) -> usize {
    let unchanged: Vec<(&str, &[u8])> = repo
        .files
        .iter()
        .filter(|(_, base, head)| base == head)
        .map(|(path, _, head)| (path.as_str(), head.as_bytes()))
        .collect();
    let inputs: Vec<FileInput<'_>> = repo
        .files
        .iter()
        .filter(|(_, base, head)| base != head)
        .map(|(path, base, head)| FileInput {
            old_path: Some(path.clone()),
            new_path: Some(path.clone()),
            old: Some(base.as_bytes()),
            new: Some(head.as_bytes()),
            old_excluded: false,
            new_excluded: false,
            line_counts: None,
        })
        .collect();
    let context = Context {
        unchanged: parse_unchanged(&unchanged, settings),
        project_files: repo.project_files.clone(),
    };
    let revision = |name: &str| RevisionInfo {
        requested: name.to_string(),
        sha: None,
    };
    let report = analyze(
        &inputs,
        settings,
        Some(context),
        revision("base"),
        revision("head"),
    )
    .expect("analysis failed");
    report.changes.len() + report.blast_radius.len()
}

fn bench(c: &mut Criterion) {
    let settings = Settings::default();
    let mut group = c.benchmark_group("analyze");
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(20));
    for n in [100, 500] {
        let repo = repo(n);
        // A sanity check, so the benchmark cannot silently measure nothing.
        assert!(
            run(&repo, &settings) > 0,
            "the synthetic change found nothing"
        );
        group.bench_with_input(BenchmarkId::from_parameter(n), &repo, |b, repo| {
            b.iter(|| black_box(run(repo, &settings)));
        });
    }
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
