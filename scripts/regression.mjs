// Runs Blastree on a fixed set of real, merged pull requests from open source
// TypeScript/JavaScript, Python and Go projects (SPEC §12.6). Each pull request
// is a single commit on the default branch: base = its parent, head = it.
//
//   node scripts/regression.mjs --work <dir> --blastree <path to blastree>
//
// <dir> receives partial clones (`--filter=blob:none`) and the JSON reports.
// The script prints every change's category counts and lists each
// `BreakingApi` finding with its evidence, for review by hand. The verdicts
// are recorded in docs/regression.md. Needs network access to github.com.

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

export const PULL_REQUESTS = [
  { repo: "sindresorhus/ky", sha: "b28ba90" },
  { repo: "sindresorhus/ky", sha: "a5ed57b" },
  { repo: "pmndrs/zustand", sha: "f0252e5" },
  { repo: "pmndrs/zustand", sha: "6213fc1" },
  { repo: "tj/commander.js", sha: "4c095d1" },
  { repo: "axios/axios", sha: "c0d4c90" },
  { repo: "encode/httpx", sha: "7b19cd5" },
  { repo: "encode/httpx", sha: "83a8518" },
  { repo: "encode/httpx", sha: "359f77d" },
  { repo: "psf/requests", sha: "84d10f0b" },
  { repo: "pallets/click", sha: "73e1550" },
  { repo: "python-attrs/attrs", sha: "c9efbf1" },
  { repo: "go-chi/chi", sha: "ae6be74" },
  { repo: "go-chi/chi", sha: "5ac7a82" },
  { repo: "go-chi/chi", sha: "be60b2e" },
  { repo: "go-chi/chi", sha: "51c977c" },
  { repo: "spf13/cobra", sha: "117698a" },
  { repo: "gin-gonic/gin", sha: "488f8c3" },
  { repo: "gin-gonic/gin", sha: "c79f5d4" },
  { repo: "gin-gonic/gin", sha: "e3118cc" },
  { repo: "gin-gonic/gin", sha: "3ab698d" },
  { repo: "gin-gonic/gin", sha: "1d5b9ba" },
  { repo: "uber-go/zap", sha: "4892335" },
  { repo: "uber-go/zap", sha: "11a750e" },
  { repo: "labstack/echo", sha: "07b3c4a" },
  { repo: "stretchr/testify", sha: "b50b016" },
  { repo: "stretchr/testify", sha: "1ee798c" },
  // Pull requests that break the public API on purpose: Blastree must flag them.
  { repo: "pmndrs/zustand", sha: "34bf82b" },
  { repo: "pmndrs/zustand", sha: "943af08" },
  { repo: "encode/httpx", sha: "8752e26" },
  { repo: "python-attrs/attrs", sha: "c422bf8" },
  { repo: "uber-go/zap", sha: "7db06bc" },
  { repo: "spf13/cobra", sha: "0960ff7" },
  { repo: "spf13/cobra", sha: "b84ef40" },
  { repo: "sirupsen/logrus", sha: "897f3dd" },
];

function option(name) {
  const index = process.argv.indexOf(`--${name}`);
  if (index === -1 || !process.argv[index + 1]) {
    console.error("usage: node scripts/regression.mjs --work <dir> --blastree <path>");
    process.exit(2);
  }
  return process.argv[index + 1];
}

const git = (cwd, ...args) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

const work = option("work");
const blastree = option("blastree");
mkdirSync(join(work, "out"), { recursive: true });

let breaking = 0;
for (const { repo, sha } of PULL_REQUESTS) {
  const dir = join(work, repo.split("/")[1]);
  if (!existsSync(dir)) {
    execFileSync("git", ["clone", "-q", "--filter=blob:none", `https://github.com/${repo}.git`, dir]);
  }
  // Fetches the head tree's blobs in one go instead of one by one.
  git(dir, "checkout", "-q", "--detach", sha);
  const subject = git(dir, "log", "-1", "--format=%s", sha);
  const report = join(work, "out", `${repo.replace("/", "-")}-${sha}.json`);
  let status = 0;
  try {
    execFileSync(
      blastree,
      ["analyze", "--repo", dir, "--base", `${sha}^`, "--head", sha, "--format", "json", "--output", report],
      { stdio: ["ignore", "ignore", "inherit"] },
    );
  } catch (error) {
    status = error.status;
  }
  const data = JSON.parse(readFileSync(report, "utf8"));
  const counts = {};
  for (const change of data.changes) counts[change.category] = (counts[change.category] ?? 0) + 1;
  const summary = Object.entries(counts)
    .map(([category, n]) => `${category} ${n}`)
    .join(", ");
  console.log(`\n${repo}@${sha} (exit ${status}): ${subject}`);
  console.log(`  ${summary || "no changes"}; risk ${data.risk.score}`);
  for (const change of data.changes.filter((c) => c.category === "breaking_api")) {
    breaking += 1;
    const symbol = change.symbol ?? change.old_symbol;
    console.log(`  BREAKING ${change.action} \`${symbol}\` in ${change.file_path}: ${change.summary}`);
    for (const e of change.evidence.filter((e) => e.category === "breaking_api")) {
      console.log(`    - ${e.kind}: ${e.detail}`);
    }
  }
}
console.log(`\n${breaking} breaking_api findings over ${PULL_REQUESTS.length} pull requests`);
