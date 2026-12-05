# Blastree

An AST-based semantic diff and blast radius engine. It compares pull requests not line by line but on the syntax tree the compiler sees: it filters out formatting and move noise, classifies the real logic changes, and computes deterministically which callers, entry points and tests in the project each change affects.

> **Status:** Phase 6. Done:
> - parsing and the canonical IR (`blastree-ast`)
> - the semantic diff (`blastree-diff`)
> - the call graph and risk score (`blastree-graph`)
> - reading from git (`blastree-git`)
> - terminal, JSON, Markdown and SARIF reports (`blastree-report`)
> - the `analyze`, `diff` and `github` commands
> - the GitHub Action (`action.yml`)
> - a browser extension for personal use (`extension/`)
>
> Languages: TypeScript, TSX, JavaScript and Python; Go for the semantic diff (its call graph support is next).
>
> The Action and the release were tried live on a private test repository.
>
> Full specification: [docs/SPEC.md](docs/SPEC.md) (Turkish copy: [docs/SPEC.tr.md](docs/SPEC.tr.md))

## Crates

| Crate | Role |
| :--- | :--- |
| `blastree-ast` | Parsing, canonical IR, normalization of equivalent spellings, Merkle hash |
| `blastree-diff` | Tree matching, actions, aggregation to the symbol level, classification |
| `blastree-graph` | Call graph, blast radius, risk score |
| `blastree-git` | Reading revisions and files through the git CLI |
| `blastree-report` | Terminal, JSON, Markdown, SARIF and GitHub annotation output |
| `blastree-engine` | The analysis pipeline from in-memory files to a report (shared by the CLI and WASM) |
| `blastree-cli` | The `blastree` command-line tool |
| `blastree-wasm` | WebAssembly bindings for the browser extension |

## Development

Requirements:

- Rust stable (the version is picked by `rust-toolchain.toml`; `rustup` is enough)
- git
- A C compiler for the tree-sitter grammars: Visual Studio C++ Build Tools on Windows, `gcc` or `clang` on Linux

Commands:

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo run -p blastree-cli -- --version
```

Usage:

```sh
# Compare the current branch with main (from the merge base)
blastree analyze --base main
# Uncommitted changes, as a Markdown summary
blastree analyze --working-tree --format markdown
# SARIF and JSON files; exit code 1 on a breaking API change
blastree analyze --base main --out-sarif blastree.sarif --out-json blastree.json --fail-on-breaking
# Compare two files directly
blastree diff old/pricing.ts new/pricing.ts
```

Settings are read from `.blastree.toml` at the repository root (see SPEC §9.3).

## GitHub Action

```yaml
name: Blastree
on:
  pull_request:
    types: [opened, synchronize, reopened]
permissions:
  contents: read
  pull-requests: write
  checks: write
jobs:
  blastree:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
        with:
          fetch-depth: 0   # merge-base needs the full history
      - uses: <owner>/blastree@v0.1.0
        with:
          fail-on-breaking: "true"
```

The Action:

- writes a single comment on the pull request and updates that same comment on later pushes;
- creates a `Blastree` check run with inline annotations;
- adds the report to the job summary.

On pull requests from forks the token is read-only, so the report appears in the job summary and the findings appear as step annotations. For inputs and outputs see [action.yml](action.yml) and SPEC §10.

## Browser extension (personal use)

The Chrome extension in `extension/` shows the semantic diff of the open GitHub pull request in the side panel. The analysis runs in the browser, with the same Rust engine compiled to WebAssembly.

- It does not touch the GitHub page.
- It sends requests only to `api.github.com`. It sends them only when you press **Analyze**, one at a time and within the rate limits.
- It does not compute the blast radius; use the Action for that.

The compliance details are in SPEC §10.8.

Building it, once (needs clang/LLVM and `cargo install wasm-bindgen-cli --version <the version in Cargo.lock>`):

```sh
rustup target add wasm32-unknown-unknown
node scripts/build-extension.mjs
```

Installing it:

1. In Chrome, open `chrome://extensions`.
2. Turn on **Developer mode**.
3. Click **Load unpacked** and choose the `extension` folder.

Then, on a pull request page, click the Blastree icon in the toolbar and press **Analyze**.

For private repositories you can enter a fine-grained token on the options page. Give it access only to the repositories you need, read-only (*Contents* and *Pull requests: Read-only*), with an expiry date.

Tests: `cd extension && npm test`.

## License

Not chosen yet.
