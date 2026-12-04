// End to end: the fake API's pull request, loaded and analyzed by the real
// WebAssembly module (built by scripts/build-extension.mjs).

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { fakeGitHub } from "./fake-github.js";
import { load, routes } from "./pull-fixture.js";

const wasmDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "wasm");
const built = existsSync(path.join(wasmDir, "blastree_wasm_bg.wasm"));
const skip = !built && "wasm/ not built: run node scripts/build-extension.mjs";

async function wasm() {
  const module = await import(new URL("../wasm/blastree_wasm.js", import.meta.url));
  await module.default({ module_or_path: readFileSync(path.join(wasmDir, "blastree_wasm_bg.wasm")) });
  return module;
}

test("analyzes a pull request loaded through the API", { skip }, async () => {
  const { analyze, analyzable, version } = await wasm();
  assert.match(version(), /^\d+\.\d+\.\d+$/);
  const { loaded } = await load(fakeGitHub(routes()), { analyzable });
  const report = JSON.parse(analyze(JSON.stringify(loaded.request)));

  assert.equal(report.stats.files_changed, 5);
  assert.equal(report.stats.files_analyzed, 4);
  assert.deepEqual(report.blast_radius, []);
  assert.deepEqual(report.non_ast_files.map((f) => [f.path, f.reason]), [["README.md", "unsupported_language"]]);
  const changes = report.changes.map((c) => [c.file_path, c.symbol, c.category, c.action]);
  assert.deepEqual(
    changes.find((c) => c[1] === "discount"),
    ["src/pricing.ts", "discount", "behavioral", "updated"],
  );
  assert.ok(changes.some((c) => c[1] === "formatPrice" && c[3] === "inserted"), JSON.stringify(changes));
  // A removed module is one file-level change.
  assert.ok(
    changes.some((c) => c[0] === "tool.py" && c[1] === null && c[3] === "deleted"),
    JSON.stringify(changes),
  );
});

test("rejects a malformed request with a message", { skip }, async () => {
  const { analyze } = await wasm();
  assert.throws(() => analyze("{}"), /invalid request/);
});
