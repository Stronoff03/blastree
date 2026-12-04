// Builds the WebAssembly module of the browser extension into extension/wasm/
// (SPEC §10.8). Needs the wasm32-unknown-unknown Rust target, clang with the
// WebAssembly backend, and wasm-bindgen-cli at the version in Cargo.lock.
//
//   node scripts/build-extension.mjs

import { execFileSync } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const target = "wasm32-unknown-unknown";
const env = { ...process.env };

// The LLVM installer for Windows does not put clang on PATH: point cc-rs at it.
const windowsLlvm = "C:/Program Files/LLVM/bin";
if (process.platform === "win32" && existsSync(path.join(windowsLlvm, "clang.exe"))) {
  const suffix = target.replaceAll("-", "_");
  env[`CC_${suffix}`] ??= path.join(windowsLlvm, "clang.exe");
  env[`AR_${suffix}`] ??= path.join(windowsLlvm, "llvm-ar.exe");
}

function run(command, args) {
  console.log(`> ${command} ${args.join(" ")}`);
  return execFileSync(command, args, { cwd: root, env, stdio: ["ignore", "pipe", "inherit"], maxBuffer: 256 << 20 });
}

// The grammar crates compile their C parsers with <stdlib.h>, which
// wasm32-unknown-unknown lacks; tree-sitter-language ships the headers that
// tree-sitter's own wasm build uses.
const metadata = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--locked"]).toString());
const language = metadata.packages.find((p) => p.name === "tree-sitter-language");
if (!language) throw new Error("tree-sitter-language is not in the dependency graph");
const include = path.join(path.dirname(language.manifest_path), "wasm", "include");
if (/\s/.test(include)) throw new Error(`the cargo registry path contains spaces: ${include}`);
env[`CFLAGS_${target.replaceAll("-", "_")}`] = `-I${include}`;

// `strip = true` would also drop the `target_features` section wasm-bindgen reads.
run("cargo", [
  "build", "--release", "--locked", "--target", target, "-p", "blastree-wasm",
  "--config", "profile.release.strip=\"debuginfo\"",
]);

const out = path.join(root, "extension", "wasm");
rmSync(out, { recursive: true, force: true });
run("wasm-bindgen", [
  "--target", "web",
  "--no-typescript",
  "--out-dir", out,
  path.join(root, "target", target, "release", "blastree_wasm.wasm"),
]);
console.log(`Built ${path.relative(root, out)}`);
