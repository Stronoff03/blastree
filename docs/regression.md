# Real pull request regression set

SPEC §12.6 asks for at least 10 real refactoring or bug fix pull requests from open source TypeScript and Python projects, with a `BreakingApi` false positive rate below 5%. This page records the set and the results. To reproduce it:

```sh
cargo build --release -p blastree-cli
node scripts/regression.mjs --work <scratch dir> --blastree target/release/blastree
```

Each pull request is one commit on the project's default branch (a squash merge). Blastree compares its parent (base) with the commit (head), and every `BreakingApi` finding is checked by hand against the project's public API.

**What counts as a false positive:** a `BreakingApi` finding that no user of the published package could notice. That means the symbol is not reachable from the package's entry points (`package.json` `main`/`exports`, or a public Python module), and nothing in the repository still references it.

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

## Result

| | Findings | False positives |
| :--- | :---: | :---: |
| First run (12 ordinary pull requests) | 8 | 8 (100%) |
| Final run (all 16 pull requests) | 5 | 0 (0%) |

All 4 intentional breaks are caught. The sample is small: 16 pull requests from 8 projects. The rate measures this set, not every project.

## The rule that came out of it

`BreakingApi` from the diff means "exported from its module". After the call graph is built, a `BreakingApi` change that leaves no dangling references in head is demoted to `Structural` when its symbol is not package API (SPEC §6.7, §7.6). The evidence stays, marked "(not part of the package API)". A symbol is package API unless:

- it is in a test file;
- it is in a Python module with a `_private` path component, and no public package re-exports it;
- it is in a TS/JS package (a `package.json` with an entry Blastree can map to a source file), and the entry does not expose it, its class, or its file through `export *`.

TS/JS code outside such a package (an application, or an entry that could not be mapped) keeps the module-level rule, so nothing is hidden when the public surface is unknown. `blastree diff` and the browser extension have no call graph, so they keep the module-level rule too.

## Seen along the way, since fixed

- When a function was deleted while another function in the same file gained a parameter of the same type, bottom-up matching mapped the deleted function's parameter onto the new one. Both changes then listed the same "`x` -> `retries`" evidence line; the categories were unaffected. The fixture `tests/fixtures/graph/package_api_ts` showed it. Bottom-up matching now keeps a node inside its enclosing definition's partner (SPEC §6.4 phase C), and the diff scenario `definition_scopes` covers both definition orders. The regression set gives the same results after the fix.
