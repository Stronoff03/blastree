# Formatter corpus

Checks that Blastree sees real formatter output as cosmetic (SPEC §12.3).

- `src/` holds hand-written files in a deliberately messy style.
- The other folders hold the same files after a real formatter, with two option sets per tool:

| Folder | Tool | Options |
| :--- | :--- | :--- |
| `prettier-default` | Prettier 3.10.2 | defaults |
| `prettier-compact` | Prettier 3.10.2 | `--no-semi --single-quote --print-width=40 --tab-width=4 --trailing-comma=none --arrow-parens=avoid --quote-props=consistent --no-bracket-spacing` |
| `black-default` | Black 26.10.1 | defaults |
| `black-narrow` | Black 26.10.1 | `--line-length=40 --skip-string-normalization --skip-magic-trailing-comma` |

`crates/blastree-diff/tests/formatters.rs` diffs every pair of versions of each file. Every change must be cosmetic, and no line may count as semantic.

The outputs are committed, so the tests never run a formatter. To regenerate them, install both tools in a scratch directory, then run:

```sh
node scripts/format-corpus.mjs \
  --prettier <dir>/node_modules/prettier/bin/prettier.cjs \
  --black <venv>/bin/black
```

Update the versions above when you regenerate.
