import assert from "node:assert/strict";
import test from "node:test";

import {
  blobUrl,
  changeLocation,
  evidenceLine,
  groupChanges,
  locationLabel,
  noiseLine,
  plural,
  statsLine,
} from "../render.js";

const report = {
  stats: {
    files_changed: 3,
    files_analyzed: 2,
    lines_added: 5,
    lines_deleted: 1,
    lines_cosmetic: 2,
    lines_structural: 0,
    lines_semantic: 4,
    noise_ratio_percent: 33,
  },
  changes: [
    { category: "cosmetic", summary: "c" },
    { category: "breaking_api", summary: "a" },
    { category: "behavioral", summary: "b" },
  ],
};

test("groups changes by severity and drops empty groups", () => {
  const groups = groupChanges(report);
  assert.deepEqual(
    groups.map((g) => [g.label, g.changes.map((c) => c.summary)]),
    [
      ["Breaking API", ["a"]],
      ["Behavioral", ["b"]],
      ["Cosmetic", ["c"]],
    ],
  );
});

test("summary lines", () => {
  assert.equal(statsLine(report), "3 files changed, 2 analyzed · +5 −1 lines");
  assert.equal(noiseLine(report), "33% of the changed lines are cosmetic or structural");
  assert.equal(plural(1, "file"), "1 file");
  assert.equal(noiseLine({ stats: { ...report.stats, lines_cosmetic: 0, lines_semantic: 0 } }), "");
});

test("locations: head side, else the base side of a removal", () => {
  assert.deepEqual(changeLocation({ file_path: "a.ts", new_span: { start: 2, end: 4 } }), {
    side: "head",
    path: "a.ts",
    start: 2,
    end: 4,
  });
  assert.deepEqual(
    changeLocation({ file_path: "b.ts", old_file_path: "a.ts", new_span: null, old_span: { start: 1, end: 1 } }),
    { side: "base", path: "a.ts", start: 1, end: 1 },
  );
  assert.equal(changeLocation({ file_path: "a.ts", new_span: null, old_span: null }), null);
});

test("blob links are built from encoded parts", () => {
  const pr = { owner: "o", repo: "r" };
  assert.equal(blobUrl(pr, "abc", "src/a b.ts", 3, 5), "https://github.com/o/r/blob/abc/src/a%20b.ts#L3-L5");
  assert.equal(blobUrl(pr, "abc", "x.py", 7, 7), "https://github.com/o/r/blob/abc/x.py#L7");
});

test("location labels collapse single lines", () => {
  assert.equal(locationLabel("a.ts", 61, 61), "a.ts:61");
  assert.equal(locationLabel("a.ts", 2, 4), "a.ts:2-4");
});

test("evidence lines", () => {
  assert.equal(
    evidenceLine({ kind: "operator_changed", new_line: 2, old_line: 2, detail: "`>` -> `>=`" }),
    "L2 operator changed: `>` -> `>=`",
  );
  assert.equal(evidenceLine({ kind: "removed", old_line: 9, new_line: null, detail: "" }), "L9 removed");
});
