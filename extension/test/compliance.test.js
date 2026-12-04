// Checks the rules of SPEC §10.8 that are visible in the files themselves:
// manifest permissions and CSP, no remote code, no HTML injection, no timers,
// and no network destination other than api.github.com.

import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const manifest = JSON.parse(readFileSync(path.join(root, "manifest.json"), "utf8"));

/** The extension's own sources (tests and generated files excluded). */
const sources = readdirSync(root)
  .filter((name) => /\.(js|html|css)$/.test(name))
  .map((name) => ({ name, text: readFileSync(path.join(root, name), "utf8") }));
const scripts = sources.filter((s) => s.name.endsWith(".js"));

test("manifest: version 3, the narrowest permissions, no page access", () => {
  assert.equal(manifest.manifest_version, 3);
  assert.deepEqual(manifest.permissions, ["sidePanel", "storage"]);
  assert.deepEqual(manifest.host_permissions, ["https://github.com/*", "https://api.github.com/*"]);
  for (const key of [
    "content_scripts",
    "web_accessible_resources",
    "externally_connectable",
    "optional_permissions",
    "optional_host_permissions",
    "update_url",
  ]) {
    assert.equal(manifest[key], undefined, key);
  }
});

test("manifest: the minimum extension-page CSP, WebAssembly allowed, no eval", () => {
  assert.deepEqual(manifest.content_security_policy, {
    extension_pages: "script-src 'self' 'wasm-unsafe-eval'; object-src 'self';",
  });
  assert.equal(manifest.content_security_policy.sandbox, undefined);
});

test("every file the manifest names is in the package", () => {
  for (const file of [
    manifest.background.service_worker,
    manifest.side_panel.default_path,
    manifest.options_page,
  ]) {
    assert.ok(existsSync(path.join(root, file)), file);
  }
});

test("no HTML injection, eval, dynamic import or timers in the sources", () => {
  const forbidden = [
    /\.innerHTML\b/,
    /\.outerHTML\b/,
    /insertAdjacentHTML/,
    /document\.write/,
    /\beval\s*\(/,
    /new\s+Function\b/,
    /\bimport\s*\(/,
    /\bsetInterval\s*\(/,
    /\bsetTimeout\s*\(/,
  ];
  for (const { name, text } of scripts) {
    for (const pattern of forbidden) assert.doesNotMatch(text, pattern, `${name}: ${pattern}`);
  }
});

test("HTML pages load only local scripts and styles, none inline", () => {
  for (const { name, text } of sources.filter((s) => s.name.endsWith(".html"))) {
    for (const match of text.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)) {
      assert.match(match[1], /src="[a-z]+\.js"/, `${name}: script without a local src`);
      assert.equal(match[2].trim(), "", `${name}: inline script`);
    }
    assert.doesNotMatch(text, /\son[a-z]+="/, `${name}: inline event handler`);
    assert.doesNotMatch(text, /(src|href)="(https?:)?\/\//, `${name}: remote resource`);
  }
});

test("the only URLs are api.github.com and github.com links", () => {
  for (const { name, text } of sources) {
    for (const [url] of text.matchAll(/\b[a-z][a-z0-9+.-]*:\/\/[^\s"'`)]+/gi)) {
      assert.match(url, /^https:\/\/(api\.)?github\.com(\/|$)/, `${name}: ${url}`);
    }
  }
  const fetching = scripts.filter((s) => /\bfetch\s*\(/.test(s.text)).map((s) => s.name);
  assert.deepEqual(fetching, ["github.js"], "only the API client calls fetch");
});

test("the generated WebAssembly glue has no eval either", { skip: !existsSync(path.join(root, "wasm")) && "wasm/ not built" }, () => {
  const glue = readFileSync(path.join(root, "wasm", "blastree_wasm.js"), "utf8");
  assert.doesNotMatch(glue, /\beval\s*\(|new\s+Function\b/);
  assert.doesNotMatch(glue, /https?:\/\//);
});
