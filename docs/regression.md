# Real pull request regression set

SPEC §12.6 asks for at least 10 real refactoring or bug fix pull requests from open source TypeScript and Python projects (Go was added with Phase 7), with a `BreakingApi` false positive rate below 5%. This page records the set and the results. To reproduce it:

```sh
cargo build --release -p blastree-cli
node scripts/regression.mjs --work <scratch dir> --blastree target/release/blastree
```

Each pull request is one commit on the project's default branch (a squash merge). Blastree compares its parent (base) with the commit (head), and every `BreakingApi` finding is checked by hand against the project's public API.

**What counts as a false positive:** a `BreakingApi` finding that no user of the published package could notice. That means the symbol is not reachable from the package's entry points (`package.json` `main`/`exports`, a public Python module, or a Go package outside `internal/` that is not `package main`), and nothing in the repository still references it.

## Ordinary refactors and fixes (no public API change)

| Pull request | Kind | Before | After | Behavioral / Structural / Cosmetic | Risk |
| :--- | :--- | :---: | :---: | :--- | :---: |
| sindresorhus/ky `b28ba90` Simplify request state and retry normalization | TS refactor | 2 | 0 | 8 / 5 / 1 | 100 |
| sindresorhus/ky `a5ed57b` Refactor | TS refactor, 33 files | 1 | 0 | 113 / 22 / 6 | 100 |
| pmndrs/zustand `f0252e5` remove duplicate module augmentation (#3443) | TS refactor | 0 | 0 | 1 / 1 / 0 | 8 |
| pmndrs/zustand `6213fc1` use latest state in post-rehydration callback (#3391) | TS fix | 0 | 0 | 3 / 0 / 0 | 28 |
| tj/commander.js `4c095d1` Refactor to wrap invalid argument (#1977) | JS refactor | 0 | 0 | 3 / 0 / 0 | 74 |
| axios/axios `c0d4c90` reject negative timeouts (#11246) | JS fix | 0 | 0 | 4 / 0 / 0 | 50 |
| encode/httpx `7b19cd5` Move utility functions from _utils.py to _client.py (#3389) | Python cross-file move | 3 | 0 | 3 / 9 / 1 | 45 |
| encode/httpx `83a8518` Move normalize header functions to _models.py (#3382) | Python cross-file move | 2 | 0 | 2 / 3 / 0 | 20 |
| encode/httpx `359f77d` Clean up URL signature (#3245) | Python type cleanup | 0 | 0 | 1 / 39 / 0 | 8 |
| psf/requests `84d10f0b` Move Request.headers back to Mapping (#7441) | Python type change | 0 | 0 | 1 / 2 / 0 | 8 |
| pallets/click `73e1550` Fix sentinel typing and its uses in parser (#3396) | Python fix | 0 | 0 | 4 / 2 / 0 | 52 |
| python-attrs/attrs `c9efbf1` Remove nonexistent symbols from __all__ (#1671) | Python cleanup | 0 | 0 | 3 / 1 / 0 | 24 |

"Before" is the first run, "after" the run with the package API rule (below). Every finding of the first run was a false positive:

- **httpx (5 findings):** functions moved out of, or renamed in, the private module `httpx/_utils.py`. httpx's `__init__.py` does not export them.
- **ky (3 findings):** `ObjectEntries` (`source/utils/types.ts`), `Required` (`source/types/common.ts`) and `InternalOptions`. They are exported from their own modules, but not from `source/index.ts`, the package entry.

The public entry files that these pull requests touched were checked by hand: nothing was removed from the public API. For example, ky `a5ed57b` changes only an internal import in `source/index.ts`, and Blastree reports that as `Structural`.

## Intentional breaking changes (controls)

These pull requests break the public API on purpose. They check that the package API rule does not hide real breaks.

| Pull request | Expected | `BreakingApi` findings |
| :--- | :--- | :--- |
| pmndrs/zustand `34bf82b` drop deprecated UseStore type (#596) | the `UseStore` type removed from the package | `UseStore` deleted (`src/react.ts`, exposed by `export * from './react'`) ✔ |
| pmndrs/zustand `943af08` remove deprecations and warnings (#892) | a member removed from an exported devtools type | `StoreApiWithDevtools` changed (`devtools?` removed) ✔ |
| encode/httpx `8752e26` Drop .read/.aread from SyncByteStream/AsyncByteStream (#2407) | two methods removed from public classes | `SyncByteStream.read` and `AsyncByteStream.aread` deleted (`httpx/_types.py`, re-exported by `httpx/__init__.py`) ✔ |
| python-attrs/attrs `c422bf8` Drop the deprecated Attribute.cmp (#939) | a property removed from a public class | `Attribute.cmp` deleted (`src/attr/_make.py`, re-exported by `attr/__init__.py`) ✔ |

The first run of the controls also flagged a deleted test method (`TestFunctional.test_cmp_deprecated_attribute` in `tests/test_functional.py`). That led to the last part of the rule: test files are never API.

## Go

The Go pull requests were added with Phase 7b, after the Go package API rule (SPEC §6.7) was already in place, so they have no "before" run.

### Ordinary refactors and fixes

| Pull request | Kind | `BreakingApi` | Behavioral / Structural / Cosmetic | Risk |
| :--- | :--- | :---: | :--- | :---: |
| go-chi/chi `ae6be74` Simplify chi.URLParam, call chi.URLParamFromCtx (#1168) | refactor | 0 | 1 / 0 / 0 | 100 |
| go-chi/chi `5ac7a82` Remove superfluous import aliases (#1166) | import cleanup, 6 files | 0 | 0 / 6 / 0 | 0 |
| go-chi/chi `be60b2e` Simplify chi.walk with slices.Concat (#1053) | refactor | 0 | 1 / 1 / 0 | 37 |
| go-chi/chi `51c977c` Refactor to use atomic type (#1019) | refactor | 0 | 2 / 1 / 0 | 26 |
| spf13/cobra `117698a` replace several vars with consts (#2328) | refactor | 0 | 1 / 0 / 0 | 8 |
| gin-gonic/gin `488f8c3` replace magic numbers with named constants (#4529) | refactor | 0 | 1 / 0 / 0 | 100 |
| gin-gonic/gin `c79f5d4` optimize error message concatenation (#4685) | refactor | 0 | 1 / 0 / 0 | 100 |
| gin-gonic/gin `e3118cc` for loop can be modernized using range over int (#4392) | refactor, 7 files | 0 | 9 / 0 / 0 | 100 |
| gin-gonic/gin `3ab698d` refactor(recovery): smart error comparison (#4142) | refactor | 0 | 2 / 1 / 0 | 100 |
| gin-gonic/gin `1d5b9ba` rename getQueryCache/getFormCache (#2375) | unexported rename | 0 | 6 / 2 / 0 | 100 |
| uber-go/zap `4892335` validate Level before opening sinks (#1589) | fix | 0 | 2 / 0 / 0 | 40 |
| uber-go/zap `11a750e` chore(internal/exit): remove deprecated function (#1137) | removal under `internal/` | 0 | 2 / 1 / 1 | 18 |
| labstack/echo `07b3c4a` clamp remaining tokens with max | refactor | 0 | 1 / 0 / 0 | 13 |
| stretchr/testify `b50b016` suite.Run: simplify running of Setup/TeardownSuite (#1769) | refactor | 0 | 1 / 0 / 0 | 6 |
| stretchr/testify `1ee798c` Remove canConvert because Go 1.16 is dropped | cleanup, 5 files | 0 | 6 / 11 / 0 | 76 |

Notes:

- **zap `11a750e`** deletes the exported function `Exit` from `internal/exit`. The diff reports it as `BreakingApi` (exported from its package), and the package API rule demotes it to `Structural` with "(not part of the package API)": Go forbids imports of `internal/` from outside the module.
- **cobra `117698a`** turns three unexported package-level `var`s into `const`s. That is a module-level `Behavioral` change, not an API change, as expected.
- **gin `e3118cc`** rewrites `for i := 0; i < n; i++` loops as `for i := range n`. The two loops do the same thing, but this is not a formatter rewrite, so the changes are `Behavioral`. That is noise for a reviewer, not a false `BreakingApi`.

### Intentional breaking changes (controls)

| Pull request | Expected | `BreakingApi` findings |
| :--- | :--- | :--- |
| uber-go/zap `7db06bc` zapslog: rename Option to HandlerOption (#1411) | an exported type renamed, with no alias | `Option` renamed to `HandlerOption`, and the five functions that take or return it (`NewHandler`, `WithName`, `WithCaller`, `WithCallerSkip`, `AddStacktraceAt`) ✔ |
| spf13/cobra `0960ff7` Rename IsHelpCommand to IsAdditionalHelpTopicCommand (#398) | an exported method renamed | `Command.IsHelpCommand` renamed ✔ |
| spf13/cobra `b84ef40` Rename BashCompDirectives to ShellCompDirectives (#1082) | an exported type renamed, with no alias | `BashCompDirective` deleted, the `Command` struct field that used it, and `Command.RegisterFlagCompletionFunc`'s parameter type ✔ |
| sirupsen/logrus `897f3dd` Rename LogrusLogger interface to FieldLogger | an exported interface renamed | `LogrusLogger` renamed to `FieldLogger` ✔ |

For each control, the head commit was searched for the old name: none of them keeps an alias, so every finding is a real break.

## Result

| | Findings | False positives |
| :--- | :---: | :---: |
| First run (12 ordinary TS/JS and Python pull requests) | 8 | 8 (100%) |
| Final run (all 16 TS/JS and Python pull requests) | 5 | 0 (0%) |
| Go (15 ordinary pull requests and 4 controls) | 11 | 0 (0%) |
| All 35 pull requests | 16 | 0 (0%) |

TS type reference edges (SPEC Phase 8) change no finding. Rerunning the whole set with them changes one risk score: zustand `943af08` goes from 41 to 49, because `devtools` and the module of `src/middleware/devtools.ts` use the changed type `StoreApiWithDevtools`, so they are now in its blast radius.

Python and Go type reference edges (SPEC Phase 9) change no finding either. One risk score changes: logrus `897f3dd` goes from 25 to 21. `logrus_test.go` declares a function that takes the renamed `FieldLogger` as a parameter type, so a test is now in the blast radius and the test coverage multiplier applies.

Monorepo workspace resolution (SPEC Phase 10) changes nothing in this set, which has no workspaces. It was checked on five TanStack Query commits instead (`1ef42087c`, `3e36f30e0`, `645d5d130`, `a1119e5a3`, `b160291d1`), a pnpm workspace of 27 library packages plus examples and integrations, by running the binaries from before and after: the findings and the unresolved import counts are the same, and the blast radius now reaches other packages. For `a1119e5a3` (an internal change to `hydrate` in `query-core`) it grows from 3 definite users to 296, in the framework packages, their tests and the examples; the risk goes from 70 to 100.

Rust support (SPEC Phase 11a) adds no Rust repository to the set yet (that is Phase 11b). It also changes tree matching: subtrees with several equal-hash candidates are matched only within the same definition scope. The rerun of the whole set gives exactly the same findings and risk scores.

All 8 intentional breaks are caught. The sample is small: 35 pull requests from 15 projects. The rate measures this set, not every project.

## The rule that came out of it

`BreakingApi` from the diff means "exported from its module". After the call graph is built, a `BreakingApi` change that leaves no dangling references in head is demoted to `Structural` when its symbol is not package API (SPEC §6.7, §7.6). The evidence stays, marked "(not part of the package API)". A symbol is package API unless:

- it is in a test file;
- it is in a Python module with a `_private` path component, and no public package re-exports it;
- it is in a TS/JS package (a `package.json` with an entry Blastree can map to a source file), and the entry does not expose it, its class, or its file through `export *`.

TS/JS code outside such a package (an application, or an entry that could not be mapped) keeps the module-level rule, so nothing is hidden when the public surface is unknown. `blastree diff` and the browser extension have no call graph, so they keep the module-level rule too.

## Seen along the way, since fixed

- When a function was deleted while another function in the same file gained a parameter of the same type, bottom-up matching mapped the deleted function's parameter onto the new one. Both changes then listed the same "`x` -> `retries`" evidence line; the categories were unaffected. The fixture `tests/fixtures/graph/package_api_ts` showed it. Bottom-up matching now keeps a node inside its enclosing definition's partner (SPEC §6.4 phase C), and the diff scenario `definition_scopes` covers both definition orders. The regression set gives the same results after the fix.
