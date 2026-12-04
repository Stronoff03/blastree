// A pull request served by the fake API, for the loader and wasm tests.

import { GitHubClient } from "../github.js";
import { fetchPull, loadFiles } from "../pull.js";

export const BASE = "b".repeat(40);
export const HEAD = "h".repeat(40);
export const MERGE = "m".repeat(40);
export const pr = { owner: "o", repo: "r", number: 7 };
export const isSource = (path) => /\.(ts|py)$/.test(path);

export const files = [
  { filename: "README.md", status: "modified", additions: 2, deletions: 1 },
  { filename: "src/format.ts", status: "added", additions: 3, deletions: 0 },
  { filename: "src/pricing.ts", status: "modified", additions: 1, deletions: 1 },
  { filename: "src/new name.ts", previous_filename: "src/old.ts", status: "renamed", additions: 0, deletions: 0 },
  { filename: "tool.py", status: "removed", additions: 0, deletions: 4 },
];

export function routes() {
  return {
    "/repos/o/r/pulls/7": {
      changed_files: files.length,
      base: { ref: "main", sha: BASE },
      head: { ref: "feature", sha: HEAD },
    },
    [`/repos/o/r/compare/${BASE}...${HEAD}?per_page=1`]: { merge_base_commit: { sha: MERGE } },
    "/repos/o/r/pulls/7/files?per_page=100&page=1": files,
    [`/repos/o/r/contents/src/format.ts?ref=${HEAD}`]: "export function formatPrice(p: number) {\n  return `$${p}`;\n}\n",
    [`/repos/o/r/contents/src/pricing.ts?ref=${MERGE}`]: "export function discount(p: number) {\n  return p > 100 ? p * 0.9 : p;\n}\n",
    [`/repos/o/r/contents/src/pricing.ts?ref=${HEAD}`]: "export function discount(p: number) {\n  return p >= 100 ? p * 0.9 : p;\n}\n",
    [`/repos/o/r/contents/src/old.ts?ref=${MERGE}`]: "export const x = 1;\n",
    [`/repos/o/r/contents/src/new%20name.ts?ref=${HEAD}`]: "export const x = 1;\n",
    [`/repos/o/r/contents/tool.py?ref=${MERGE}`]: "def run():\n    pass\n",
  };
}

export async function load(github, options = {}) {
  const client = new GitHubClient({ fetch: github.fetch });
  const pull = await fetchPull(client, pr);
  const loaded = await loadFiles(client, pr, pull, { analyzable: isSource, ...options });
  return { client, loaded };
}
