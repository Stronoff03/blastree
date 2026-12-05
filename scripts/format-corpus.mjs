// Regenerates the formatter corpus (SPEC §12.3): every file in
// tests/fixtures/formatters/src is run through a real formatter (Prettier
// for TS/JS, Black for Python, gofmt for Go) with two different option sets,
// and the output is written next to it. The outputs are committed; tests
// never run the formatters.
//
//   node scripts/format-corpus.mjs \
//     [--prettier <dir>/node_modules/prettier/bin/prettier.cjs] \
//     [--black <venv>/bin/black] \
//     [--gofmt <go root>/bin/gofmt]
//
// Only the variants of the tools given are regenerated, so one tool can be
// updated without installing the others. Prettier and Black must be
// installed by hand (e.g. `npm install prettier` and `pip install black` in a
// scratch directory); gofmt ships with Go. Record the versions in
// tests/fixtures/formatters/README.md when regenerating.

import { execFileSync } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(fileURLToPath(import.meta.url), "..", "..", "tests", "fixtures", "formatters");

function option(name) {
  const index = process.argv.indexOf(`--${name}`);
  return index === -1 ? undefined : process.argv[index + 1];
}

const tools = { prettier: option("prettier"), black: option("black"), gofmt: option("gofmt") };
if (!Object.values(tools).some(Boolean)) {
  console.error(
    "usage: node scripts/format-corpus.mjs [--prettier <path>] [--black <path>] [--gofmt <path>]",
  );
  process.exit(2);
}

const VARIANTS = {
  "prettier-default": { tool: "prettier", args: [] },
  "prettier-compact": {
    tool: "prettier",
    args: [
      "--no-semi",
      "--single-quote",
      "--print-width=40",
      "--tab-width=4",
      "--trailing-comma=none",
      "--arrow-parens=avoid",
      "--quote-props=consistent",
      "--no-bracket-spacing",
    ],
  },
  "black-default": { tool: "black", args: [] },
  "black-narrow": {
    tool: "black",
    args: ["--line-length=40", "--skip-string-normalization", "--skip-magic-trailing-comma"],
  },
  "gofmt-default": { tool: "gofmt", args: [] },
  "gofmt-simplify": { tool: "gofmt", args: ["-s"] },
};

const toolFor = (file) => ({ ".py": "black", ".go": "gofmt" })[extname(file)] ?? "prettier";

function format(tool, args, file, source) {
  // Every tool reads stdin and writes stdout; the path only picks the parser.
  const [command, commandArgs] = {
    prettier: [process.execPath, [tools.prettier, ...args, `--stdin-filepath=${file}`]],
    black: [tools.black, [...args, "--quiet", `--stdin-filename=${file}`, "-"]],
    gofmt: [tools.gofmt, args],
  }[tool];
  return execFileSync(command, commandArgs, { input: source, encoding: "utf8" });
}

const sources = readdirSync(join(root, "src")).sort();
for (const [variant, { tool, args }] of Object.entries(VARIANTS)) {
  if (!tools[tool]) continue;
  const dir = join(root, variant);
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir);
  for (const file of sources.filter((f) => toolFor(f) === tool)) {
    const source = readFileSync(join(root, "src", file), "utf8");
    writeFileSync(join(dir, file), format(tool, args, file, source).replaceAll("\r\n", "\n"));
    console.log(`${variant}/${file}`);
  }
}
