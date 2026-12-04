import assert from "node:assert/strict";
import test from "node:test";

import { BudgetError } from "../github.js";
import { filePaths, parsePullUrl, requestsNeeded } from "../pull.js";
import { fakeGitHub } from "./fake-github.js";
import { HEAD, MERGE, files, load, routes } from "./pull-fixture.js";

test("parses pull request URLs on github.com only", () => {
  assert.deepEqual(parsePullUrl("https://github.com/o/r/pull/12"), { owner: "o", repo: "r", number: 12 });
  assert.deepEqual(parsePullUrl("https://github.com/o/r/pull/12/files#diff-1"), { owner: "o", repo: "r", number: 12 });
  assert.equal(parsePullUrl("https://github.com/o/r/pulls"), null);
  assert.equal(parsePullUrl("https://github.com/o/r/pull/12abc"), null);
  assert.equal(parsePullUrl("http://github.com/o/r/pull/12"), null);
  assert.equal(parsePullUrl("https://gist.github.com/o/r/pull/12"), null);
  assert.equal(parsePullUrl("https://example.com/o/r/pull/12"), null);
  assert.equal(parsePullUrl("not a url"), null);
});

test("old and new paths follow the file status", () => {
  assert.deepEqual(filePaths({ filename: "a", status: "added" }), { old_path: null, new_path: "a" });
  assert.deepEqual(filePaths({ filename: "a", status: "copied", previous_filename: "b" }), { old_path: null, new_path: "a" });
  assert.deepEqual(filePaths({ filename: "a", status: "removed" }), { old_path: "a", new_path: null });
  assert.deepEqual(filePaths({ filename: "a", status: "renamed", previous_filename: "b" }), { old_path: "b", new_path: "a" });
  assert.deepEqual(filePaths({ filename: "a", status: "modified" }), { old_path: "a", new_path: "a" });
});

test("loads both sides from the merge base and the head, one request at a time", async () => {
  const github = fakeGitHub(routes());
  const { loaded } = await load(github);
  assert.equal(loaded.mergeBase, MERGE);
  assert.deepEqual(loaded.request.base, { requested: "main", sha: MERGE });
  assert.deepEqual(loaded.request.head, { requested: "feature", sha: HEAD });
  const byPath = Object.fromEntries(loaded.request.files.map((f) => [f.new_path ?? f.old_path, f]));
  assert.deepEqual(byPath["README.md"], {
    old_path: "README.md",
    new_path: "README.md",
    omitted: "not_analyzable",
    lines_added: 2,
    lines_deleted: 1,
  });
  assert.equal(byPath["src/format.ts"].old, null);
  assert.match(byPath["src/format.ts"].new, /formatPrice/);
  assert.match(byPath["src/pricing.ts"].old, /p > 100/);
  assert.match(byPath["src/pricing.ts"].new, /p >= 100/);
  assert.equal(byPath["src/new name.ts"].old_path, "src/old.ts");
  assert.equal(byPath["tool.py"].new, null);
  assert.equal(github.maxInFlight, 1);
  // PR, compare, one page of files and 6 contents.
  assert.equal(github.counted, 9);
  assert.ok(github.counted <= 1 + requestsNeeded(files.length, 50));
  assert.ok(!github.calls.some((c) => c.url.includes("README")), "non-source files are never fetched");
});

test("files over the limit are omitted, not fetched", async () => {
  const github = fakeGitHub(routes());
  const { loaded } = await load(github, { maxFiles: 1 });
  const omitted = loaded.request.files.filter((f) => f.omitted === "limit").map((f) => f.new_path ?? f.old_path);
  assert.deepEqual(omitted, ["src/pricing.ts", "src/new name.ts", "tool.py"]);
  assert.equal(loaded.omittedForLimit, 3);
  assert.equal(github.counted, 4);
});

test("refuses to start when the budget is too small", async () => {
  const github = fakeGitHub(routes(), { remaining: 12, limit: 60 });
  await assert.rejects(load(github), (error) => {
    assert.ok(error instanceof BudgetError);
    assert.equal(error.needed, 12);
    assert.match(error.message, /save a token/);
    return true;
  });
  assert.equal(github.counted, 1, "only the pull request was read");
});

test("cached contents are not fetched again", async () => {
  const github = fakeGitHub(routes());
  const cache = new Map();
  await load(github, { cache });
  const first = github.counted;
  await load(github, { cache });
  assert.equal(github.counted - first, 3, "PR, compare and the file list only");
});

test("the request estimate covers pages and both sides", () => {
  assert.equal(requestsNeeded(0, 50), 2);
  assert.equal(requestsNeeded(5, 50), 12);
  assert.equal(requestsNeeded(250, 50), 104);
  assert.equal(requestsNeeded(5000, 200), 431);
});
