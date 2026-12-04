// GitHub REST API client of the extension (SPEC §10.8). It talks only to
// api.github.com, sends one request at a time, never retries, and stops at the
// first rate-limit response.

export const API = "https://api.github.com";
const API_VERSION = "2022-11-28";

/** The API refused for a rate limit; `resetAt` is when to try again. */
export class RateLimitError extends Error {
  constructor(resetAt) {
    super(`GitHub API rate limit reached; try again after ${resetAt.toLocaleTimeString()}`);
    this.name = "RateLimitError";
    this.resetAt = resetAt;
  }
}

/** 404: missing, or private and the token (if any) has no access to it. */
export class NotFoundError extends Error {
  constructor(path) {
    super(`Not found or no access: ${path}. For a private repository, save a token with read access to it.`);
    this.name = "NotFoundError";
  }
}

export class ApiError extends Error {
  constructor(status, path, message) {
    super(`GitHub API ${status} for ${path}${message ? `: ${message}` : ""}`);
    this.name = "ApiError";
    this.status = status;
  }
}

/** Too few requests left in the hourly budget for this analysis. */
export class BudgetError extends Error {
  constructor(needed, remaining, resetAt) {
    super(
      `This analysis needs up to ${needed} API requests but ${remaining} are left until ` +
        `${resetAt.toLocaleTimeString()}. Try again later${remaining <= 60 ? " or save a token" : ""}.`,
    );
    this.name = "BudgetError";
    this.needed = needed;
    this.remaining = remaining;
    this.resetAt = resetAt;
  }
}

/** Encodes each segment of a repository path for a URL. */
export function encodePath(path) {
  return path.split("/").map(encodeURIComponent).join("/");
}

export class GitHubClient {
  /**
   * @param {object} options
   * @param {typeof fetch} options.fetch
   * @param {string} [options.token] fine-grained, read-only token for private repositories
   * @param {() => number} [options.now] milliseconds since the epoch
   */
  constructor({ fetch, token, now = Date.now }) {
    this.fetch = fetch;
    this.token = token || "";
    this.now = now;
    /** Requests sent, `GET /rate_limit` excluded (it does not count). */
    this.requests = 0;
    this.queue = Promise.resolve();
  }

  /**
   * GET `path` (beginning with `/`) on api.github.com. Requests are chained, so
   * at most one is in flight however callers await them.
   * @returns {Promise<{ json?: any, text?: string }>}
   */
  get(path, { raw = false } = {}) {
    const result = this.queue.then(() => this.send(path, raw));
    this.queue = result.catch(() => {});
    return result;
  }

  async send(path, raw) {
    if (!path.startsWith("/")) throw new Error(`not an API path: ${path}`);
    const headers = {
      Accept: raw ? "application/vnd.github.raw+json" : "application/vnd.github+json",
      "X-GitHub-Api-Version": API_VERSION,
    };
    if (this.token) headers.Authorization = `Bearer ${this.token}`;
    if (path !== "/rate_limit") this.requests += 1;
    const response = await this.fetch(`${API}${path}`, {
      method: "GET",
      headers,
      // The browser's github.com session is never used.
      credentials: "omit",
      redirect: "follow",
    });
    if (response.ok) {
      return raw ? { text: await response.text() } : { json: await response.json() };
    }
    const limited = this.rateLimit(response);
    if (limited) throw new RateLimitError(limited);
    if (response.status === 404) throw new NotFoundError(path);
    let message = "";
    try {
      message = (await response.json()).message ?? "";
    } catch {
      // Not JSON.
    }
    throw new ApiError(response.status, path, message);
  }

  /** When a 403/429 is a rate limit, the time to wait until; else null. */
  rateLimit(response) {
    if (response.status !== 403 && response.status !== 429) return null;
    const retryAfter = Number(response.headers.get("retry-after"));
    if (retryAfter > 0) return new Date(this.now() + retryAfter * 1000);
    if (response.headers.get("x-ratelimit-remaining") === "0") {
      const reset = Number(response.headers.get("x-ratelimit-reset"));
      return new Date(reset > 0 ? reset * 1000 : this.now() + 60_000);
    }
    // A secondary limit without headers: GitHub asks to wait at least a minute.
    if (response.status === 429) return new Date(this.now() + 60_000);
    return null;
  }

  /** The core budget: `{ remaining, resetAt }`. Does not count as a request. */
  async budget() {
    const { json } = await this.get("/rate_limit");
    const core = json.resources?.core ?? json.rate;
    return { remaining: core.remaining, limit: core.limit, resetAt: new Date(core.reset * 1000) };
  }
}
