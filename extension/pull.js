// Loads a pull request through the API into the request the WebAssembly
// module analyzes (SPEC §10.8): the pull request, its merge base, the changed
// files, and both sides of each analyzable file, within a request budget.

import { BudgetError, encodePath } from "./github.js";

export const DEFAULT_MAX_FILES = 50;
export const MAX_FILES_LIMIT = 200;
const FILES_PER_PAGE = 100;
/** The pull request files endpoint lists at most this many files. */
const MAX_LISTED_FILES = 3000;
/** Requests kept back from the budget for the user's other tools. */
const BUDGET_MARGIN = 5;

/** `{ owner, repo, number }` of a github.com pull request URL, else null. */
export function parsePullUrl(url) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }
  if (parsed.protocol !== "https:" || parsed.hostname !== "github.com") return null;
  const match = parsed.pathname.match(/^\/([^/]+)\/([^/]+)\/pull\/(\d+)(?:\/|$)/);
  if (!match) return null;
  return {
    owner: decodeURIComponent(match[1]),
    repo: decodeURIComponent(match[2]),
    number: Number(match[3]),
  };
}

export function pullKey(pr) {
  return `${pr.owner}/${pr.repo}#${pr.number}`;
}

function repoPath(pr) {
  return `/repos/${encodeURIComponent(pr.owner)}/${encodeURIComponent(pr.repo)}`;
}

/** Old and new paths of a pull request file; copies count as added files. */
export function filePaths(file) {
  switch (file.status) {
    case "added":
    case "copied":
      return { old_path: null, new_path: file.filename };
    case "removed":
      return { old_path: file.filename, new_path: null };
    case "renamed":
      return { old_path: file.previous_filename ?? file.filename, new_path: file.filename };
    default:
      return { old_path: file.filename, new_path: file.filename };
  }
}

/** Upper bound of the requests {@link loadFiles} sends. */
export function requestsNeeded(changedFiles, maxFiles) {
  const listed = Math.min(changedFiles, MAX_LISTED_FILES);
  const pages = Math.max(1, Math.ceil(listed / FILES_PER_PAGE));
  return 1 + pages + 2 * Math.min(listed, maxFiles);
}

/** The pull request: one request. */
export async function fetchPull(client, pr) {
  const { json } = await client.get(`${repoPath(pr)}/pulls/${pr.number}`);
  return json;
}

/**
 * Everything else, after a budget check: merge base, file list, contents.
 * @param {GitHubClient} client from github.js
 * @param {object} options
 * @param {(path: string) => boolean} options.analyzable worth fetching
 * @param {number} [options.maxFiles] analyzable files to fetch at most
 * @param {Map<string, string>} [options.cache] contents by repository, SHA and path
 * @param {(done: number, total: number) => void} [options.onProgress]
 */
export async function loadFiles(client, pr, pull, options) {
  const { analyzable, cache = new Map(), onProgress = () => {} } = options;
  const maxFiles = Math.min(Math.max(1, options.maxFiles ?? DEFAULT_MAX_FILES), MAX_FILES_LIMIT);

  const needed = requestsNeeded(pull.changed_files ?? 0, maxFiles);
  const budget = await client.budget();
  if (budget.remaining < needed + BUDGET_MARGIN) {
    throw new BudgetError(needed, budget.remaining, budget.resetAt);
  }

  const base = repoPath(pr);
  const headSha = pull.head.sha;
  // The diff starts at the merge base, like GitHub's "Files changed".
  const { json: comparison } = await client.get(
    `${base}/compare/${pull.base.sha}...${headSha}?per_page=1`,
  );
  const mergeBase = comparison.merge_base_commit.sha;

  const listed = [];
  const pages = Math.max(1, Math.ceil(Math.min(pull.changed_files ?? 0, MAX_LISTED_FILES) / FILES_PER_PAGE));
  for (let page = 1; page <= pages; page += 1) {
    const { json } = await client.get(
      `${base}/pulls/${pr.number}/files?per_page=${FILES_PER_PAGE}&page=${page}`,
    );
    listed.push(...json);
    if (json.length < FILES_PER_PAGE) break;
  }

  const wanted = listed.filter((file) => {
    const { old_path, new_path } = filePaths(file);
    return [old_path, new_path].some((path) => path && analyzable(path));
  });
  const fetched = new Set(wanted.slice(0, maxFiles));
  const total = [...fetched].reduce((n, file) => {
    const { old_path, new_path } = filePaths(file);
    return n + (old_path ? 1 : 0) + (new_path ? 1 : 0);
  }, 0);
  let done = 0;
  onProgress(done, total);

  const contents = async (sha, path) => {
    const key = `${pr.owner}/${pr.repo}@${sha}:${path}`;
    if (!cache.has(key)) {
      const { text } = await client.get(`${base}/contents/${encodePath(path)}?ref=${sha}`, {
        raw: true,
      });
      cache.set(key, text);
    }
    done += 1;
    onProgress(done, total);
    return cache.get(key);
  };

  const files = [];
  for (const file of listed) {
    const paths = filePaths(file);
    const lines = { lines_added: file.additions ?? 0, lines_deleted: file.deletions ?? 0 };
    if (!fetched.has(file)) {
      const omitted = wanted.includes(file) ? "limit" : "not_analyzable";
      files.push({ ...paths, omitted, ...lines });
      continue;
    }
    files.push({
      ...paths,
      old: paths.old_path ? await contents(mergeBase, paths.old_path) : null,
      new: paths.new_path ? await contents(headSha, paths.new_path) : null,
    });
  }

  return {
    request: {
      base: { requested: pull.base.ref, sha: mergeBase },
      head: { requested: pull.head.ref, sha: headSha },
      files,
    },
    mergeBase,
    headSha,
    omittedForLimit: wanted.length - fetched.size,
    unlisted: Math.max(0, (pull.changed_files ?? 0) - listed.length),
  };
}
