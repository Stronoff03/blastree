// Side panel: finds the pull request in the active tab and, when the user
// clicks Analyze, loads it through the API and analyzes it in WebAssembly.
// Nothing is requested before the click (SPEC §10.8).

import init, { analyze, analyzable, version } from "./wasm/blastree_wasm.js";
import { GitHubClient } from "./github.js";
import { DEFAULT_MAX_FILES, fetchPull, loadFiles, parsePullUrl, pullKey } from "./pull.js";
import { renderReport } from "./render.js";

const $ = (id) => document.getElementById(id);

/** File contents by repository, SHA and path; immutable, so never stale. */
const contentCache = new Map();
/** Last report per pull request, reused while its head SHA is unchanged. */
const reports = new Map();
let current = null;
let busy = false;
const ready = init();

function status(message) {
  $("status").textContent = message;
}

async function activePull() {
  const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  // The URL is visible only for github.com tabs (host permission).
  return tab?.url ? parsePullUrl(tab.url) : null;
}

async function refreshTarget() {
  const pr = await activePull();
  const key = (p) => (p ? pullKey(p) : "");
  const changed = key(pr) !== key(current);
  current = pr;
  $("target").textContent = pr
    ? `${pr.owner}/${pr.repo} #${pr.number}`
    : "Open a pull request on github.com to analyze it.";
  $("analyze").disabled = !pr || busy;
  if (changed) {
    status("");
    const cached = pr && reports.get(pullKey(pr));
    if (cached) {
      renderReport($("report"), cached.report, cached.context);
    } else {
      $("report").replaceChildren();
    }
  }
}

async function run() {
  const pr = current;
  if (!pr || busy) return;
  busy = true;
  $("analyze").disabled = true;
  try {
    await ready;
    const { token, maxFiles } = await chrome.storage.local.get(["token", "maxFiles"]);
    const client = new GitHubClient({ fetch: globalThis.fetch.bind(globalThis), token });
    status("Reading the pull request…");
    const pull = await fetchPull(client, pr);

    const key = pullKey(pr);
    const cached = reports.get(key);
    if (cached && cached.context.headSha === pull.head.sha) {
      renderReport($("report"), cached.report, cached.context);
      status("No new commits since the last analysis.");
      return usage(client);
    }

    const loaded = await loadFiles(client, pr, pull, {
      analyzable,
      maxFiles: maxFiles ?? DEFAULT_MAX_FILES,
      cache: contentCache,
      onProgress: (done, total) => status(`Fetching files… ${done}/${total}`),
    });
    status("Analyzing…");
    const report = JSON.parse(analyze(JSON.stringify(loaded.request)));
    const context = { pr, headSha: loaded.headSha, mergeBase: loaded.mergeBase };
    reports.set(key, { report, context });
    if (pullKey(current ?? pr) === key) renderReport($("report"), report, context);

    const notes = [];
    if (loaded.omittedForLimit > 0) {
      notes.push(`${loaded.omittedForLimit} analyzable files skipped (file limit in Settings)`);
    }
    if (loaded.unlisted > 0) notes.push(`${loaded.unlisted} files not listed by the GitHub API`);
    status(notes.length > 0 ? `Done. ${notes.join("; ")}.` : "Done.");
    await usage(client);
  } catch (error) {
    // Rate limits are not retried: the message says when to try again.
    status(error.message);
  } finally {
    busy = false;
    $("analyze").disabled = !current;
  }
}

async function usage(client) {
  try {
    const budget = await client.budget();
    $("usage").textContent =
      `${client.requests} API requests used; ${budget.remaining}/${budget.limit} left ` +
      `until ${budget.resetAt.toLocaleTimeString()}.`;
  } catch {
    $("usage").textContent = `${client.requests} API requests used.`;
  }
}

$("analyze").addEventListener("click", run);
chrome.tabs.onActivated.addListener(refreshTarget);
chrome.tabs.onUpdated.addListener((_tabId, change) => {
  if (change.url) refreshTarget();
});
chrome.windows.onFocusChanged.addListener(refreshTarget);
ready.then(() => {
  $("version").textContent = `v${version()}`;
});
refreshTarget();
