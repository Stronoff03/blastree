import assert from "node:assert/strict";
import test from "node:test";

import {
  ApiError,
  GitHubClient,
  NotFoundError,
  RateLimitError,
  encodePath,
} from "../github.js";
import { fakeGitHub, json } from "./fake-github.js";

test("requests go to api.github.com without cookies, one at a time", async () => {
  const github = fakeGitHub({ "/a": { n: 1 }, "/b": { n: 2 }, "/c": "raw text" });
  const client = new GitHubClient({ fetch: github.fetch });
  const results = await Promise.all([
    client.get("/a"),
    client.get("/b"),
    client.get("/c", { raw: true }),
  ]);
  assert.deepEqual(results, [{ json: { n: 1 } }, { json: { n: 2 } }, { text: "raw text" }]);
  assert.equal(github.maxInFlight, 1);
  assert.equal(client.requests, 3);
  for (const { url, init } of github.calls) {
    assert.ok(url.startsWith("https://api.github.com/"), url);
    assert.equal(init.credentials, "omit");
    assert.equal(init.method, "GET");
    assert.equal(init.headers["X-GitHub-Api-Version"], "2022-11-28");
    assert.equal(init.headers.Authorization, undefined);
  }
  assert.equal(github.calls[2].init.headers.Accept, "application/vnd.github.raw+json");
});

test("the token is sent only as a bearer header", async () => {
  const github = fakeGitHub({ "/a": {} });
  const client = new GitHubClient({ fetch: github.fetch, token: "github_pat_secret" });
  await client.get("/a");
  assert.equal(github.calls[0].init.headers.Authorization, "Bearer github_pat_secret");
  assert.ok(!github.calls[0].url.includes("secret"));
});

test("rejects anything that is not an API path", async () => {
  const github = fakeGitHub({});
  const client = new GitHubClient({ fetch: github.fetch });
  await assert.rejects(client.get("https://example.com/x"), /not an API path/);
  assert.equal(github.calls.length, 0);
});

test("a primary rate limit stops at once, until the reset time", async () => {
  let hits = 0;
  const github = fakeGitHub({
    "/a": () => {
      hits += 1;
      return json({ message: "API rate limit exceeded" }, 403, {
        "x-ratelimit-remaining": "0",
        "x-ratelimit-reset": "1900000000",
      });
    },
  });
  const client = new GitHubClient({ fetch: github.fetch });
  await assert.rejects(client.get("/a"), (error) => {
    assert.ok(error instanceof RateLimitError);
    assert.equal(error.resetAt.getTime(), 1_900_000_000_000);
    return true;
  });
  assert.equal(hits, 1, "never retried");
});

test("a secondary rate limit honors retry-after, else waits a minute", async () => {
  const now = () => 1_000_000;
  const github = fakeGitHub({
    "/a": () => json({ message: "secondary" }, 403, { "retry-after": "30" }),
    "/b": () => json({ message: "secondary" }, 429),
  });
  const client = new GitHubClient({ fetch: github.fetch, now });
  await assert.rejects(client.get("/a"), (e) => e instanceof RateLimitError && e.resetAt.getTime() === 1_030_000);
  await assert.rejects(client.get("/b"), (e) => e instanceof RateLimitError && e.resetAt.getTime() === 1_060_000);
});

test("404 and other errors are reported, not retried", async () => {
  const github = fakeGitHub({
    "/forbidden": () => json({ message: "Resource not accessible" }, 403),
  });
  const client = new GitHubClient({ fetch: github.fetch });
  await assert.rejects(client.get("/missing"), NotFoundError);
  await assert.rejects(client.get("/forbidden"), (e) => {
    assert.ok(e instanceof ApiError);
    assert.match(e.message, /403 .*Resource not accessible/);
    return true;
  });
  assert.equal(github.calls.length, 2);
  // A failure does not block the queue.
  await assert.rejects(client.get("/missing"), NotFoundError);
});

test("the budget comes from /rate_limit, which is not counted", async () => {
  const github = fakeGitHub({}, { remaining: 42, limit: 60, reset: 1_900_000_000 });
  const client = new GitHubClient({ fetch: github.fetch });
  const budget = await client.budget();
  assert.deepEqual(budget, { remaining: 42, limit: 60, resetAt: new Date(1_900_000_000_000) });
  assert.equal(client.requests, 0);
});

test("paths are encoded segment by segment", () => {
  assert.equal(encodePath("src/a b/#x?.ts"), "src/a%20b/%23x%3F.ts");
});
