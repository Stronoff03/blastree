# Blastree

**Semantic diff and blast radius analysis for pull requests.**

Blastree compares two versions of a codebase on the syntax tree, not line by line. It:

- filters out formatting, reordering and move noise;
- names the real logic changes (a changed condition, an operator, a new required parameter);
- follows the call graph to find which callers, entry points and tests each change can affect;
- turns that into a deterministic risk score.

The engine is written in Rust on top of [tree-sitter](https://tree-sitter.github.io/). The same input always gives the same output, byte for byte.

> **Status:** early development (0.1.0). The engine, the CLI and the GitHub Action work end to end, but the output format may still change before 1.0.

## Example

On a branch that reformats `formatPrice` and changes `applyDiscount`:

```text
$ blastree analyze --base main
Blastree 0.1.0: main (c9c66ba0a43e) -> HEAD (1621d70c3be9)
Risk 22/100 (Low risk); 4 of 8 changed lines (50%) are cosmetic or structural
1 file changed, 1 analyzed on the AST, +4 -4 lines; changes: 0 breaking, 1 behavioral, 0 structural, 1 cosmetic

Behavioral changes (1)
  src/pricing.ts:1-6  Changed function `applyDiscount`
    - signature_changed (L1): added `cap: number`
    - signature_changed (L1): required parameter `cap` added (not part of the package API)
    - operator_changed (L2): `>` -> `>=`
    - call_changed (L5): added `Math.max(price * (1 - rate), cap)`

Cosmetic changes (1)
  (hidden; enable report.show_cosmetic to list them)

Blast radius
  src/pricing.ts::applyDiscount  Affects 1 definite and 0 possible caller, e.g. checkoutTotal <- applyDiscount.
    entry points: checkoutTotal (public API)
    hop 1  checkoutTotal  src/cart.ts:3  [exact]

Risk score
  behavioral_change          x1   +8
  direct_caller              x1   +4
  entry_point                x1   +10
```

The quote style and semicolon change in `formatPrice` is cosmetic, so it is counted but not listed.

## What it detects

Every change to a symbol falls into one of four categories:

| Category | Meaning | Examples |
| :--- | :--- | :--- |
| **Breaking API** | Code outside the package can break | a required parameter added to an exported function, an exported symbol removed or moved without a re-export |
| **Behavioral** | The program may behave differently | a changed condition, operator, literal, call or return value |
| **Structural** | Same behavior, different shape | a moved function, a renamed local variable, reordered imports |
| **Cosmetic** | Only the spelling changed | whitespace, comments, quote style, trailing commas, `0x1F` vs `31` |

The blast radius follows every changed symbol through the call graph to its callers, up to a configurable depth. Each edge is marked `exact` (the same file, or resolved through an import), `same_module` (resolved indirectly: a barrel re-export, inheritance, another file of the same Go package) or `heuristic` (matched by name). Entry points such as the package's public API, `main` and CLI handlers raise the risk score.

## Language support

| Language | Extensions | Semantic diff | Call graph and blast radius |
| :--- | :--- | :---: | :---: |
| TypeScript | `.ts`, `.mts`, `.cts` | yes | yes |
| TSX | `.tsx` | yes | yes |
| JavaScript | `.js`, `.jsx`, `.mjs`, `.cjs` | yes | yes |
| Python | `.py`, `.pyi` | yes | yes |
| Go | `.go` | yes | yes |
| Rust | `.rs` | yes | same file and by name only (full call graph planned) |

Files in other languages are still listed with their line counts, but they are not analyzed on the AST.

## Installation

Each [release](https://github.com/Stronoff03/blastree/releases) has prebuilt binaries for Linux (x86_64 and ARM64, static), macOS (Intel and Apple silicon) and Windows (x86_64), each with a `.sha256` checksum file.

Blastree is not on crates.io yet. To build it from source (see [Development](#development) for the requirements):

```sh
cargo install --locked --git https://github.com/Stronoff03/blastree blastree-cli
```

This installs the `blastree` binary.

## Usage

```sh
# Compare the current branch with main (from the merge base, like GitHub does)
blastree analyze --base main

# Uncommitted changes, as a Markdown summary
blastree analyze --working-tree --format markdown

# SARIF and JSON files; exit code 1 on a breaking API change
blastree analyze --base main --out-sarif blastree.sarif --out-json blastree.json --fail-on-breaking

# Compare two files directly
blastree diff old/pricing.ts new/pricing.ts
```

Exit codes:

- `0`: success;
- `1`: a configured threshold was crossed (`--fail-on-breaking`, a maximum risk score);
- `2`: invalid arguments or configuration, a git failure or another error.

Settings are read from `.blastree.toml` at the repository root: excluded paths, test file patterns, entry points, the call graph depth, the gates (`fail_on_breaking`, `max_risk_score`) and report options. See [SPEC §9.3](docs/SPEC.md).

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
      - uses: Stronoff03/blastree@v0.1.0
        with:
          fail-on-breaking: "true"
```

The Action downloads the prebuilt binary of the release it is used at (`@v0.1.0` above) and checks its SHA-256 checksum before running it. It runs on Linux, macOS and Windows runners.

The Action:

- writes a single comment on the pull request and updates that same comment on later pushes;
- creates a `Blastree` check run with inline annotations;
- adds the report to the job summary.

On pull requests from forks the token is read-only. In that case the report appears in the job summary, and the findings appear as step annotations. For all inputs and outputs see [action.yml](action.yml) and [SPEC §10](docs/SPEC.md).

## How it works

1. **Read.** `blastree-git` finds the merge base and reads both revisions through the git CLI, in memory.
2. **Parse.** `blastree-ast` parses each file with tree-sitter into a canonical tree. Equivalent spellings are made equal (quotes, number bases, parentheses, trailing commas), and every subtree gets a Merkle hash.
3. **Match.** `blastree-diff` matches the two trees GumTree-style (top-down by hash, bottom-up by similarity, then a recovery pass). It turns the matches into actions, groups them by symbol and classifies each symbol's change. Functions moved across files are matched too.
4. **Propagate.** `blastree-graph` builds the call graph of the head revision, walks it backwards from each changed symbol and computes the risk score.
5. **Report.** `blastree-report` writes terminal, JSON, Markdown, SARIF or GitHub annotation output.

The full specification, including every rule and the design decisions behind them, is in [docs/SPEC.md](docs/SPEC.md). A Turkish copy is in [docs/SPEC.tr.md](docs/SPEC.tr.md).

### Crates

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

- Rust stable (`rust-toolchain.toml` picks the version; `rustup` is enough);
- git;
- a C compiler for the tree-sitter grammars: Visual Studio C++ Build Tools on Windows, `gcc` or `clang` on Linux and macOS.

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo bench -p blastree-engine   # the criterion benchmark
```

Snapshot tests use [insta](https://insta.rs/). After an intended output change, review the new snapshots with `cargo insta review`.

## Browser extension (personal use)

The Chrome extension in `extension/` shows the semantic diff of the open GitHub pull request in the side panel. It is meant for personal use and is not published on the Chrome Web Store. The analysis runs in the browser, with the same Rust engine compiled to WebAssembly.

- It does not change the GitHub page.
- It sends requests only to `api.github.com`, and only when you press **Analyze**: one at a time and within the rate limits.
- It does not compute the blast radius; use the Action for that.

The compliance details are in [SPEC §10.8](docs/SPEC.md).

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

For private repositories you can enter a fine-grained token on the options page. The token stays in the extension's local storage. Give it access only to the repositories you need, read-only (*Contents* and *Pull requests: Read-only*), with an expiry date.

Tests: `cd extension && npm test`.

## Note

This project was built with AI assistance.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
