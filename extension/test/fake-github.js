// A fake fetch for api.github.com: routes by path, records every call, and
// tracks how many requests are in flight at once.

export function fakeGitHub(routes, { remaining = 5000, limit = 5000, reset = 1_900_000_000 } = {}) {
  const calls = [];
  let inFlight = 0;
  let maxInFlight = 0;

  async function fetch(url, init) {
    calls.push({ url, init });
    inFlight += 1;
    maxInFlight = Math.max(maxInFlight, inFlight);
    try {
      await new Promise((resolve) => setTimeout(resolve, 1));
      const parsed = new URL(url);
      const path = `${parsed.pathname}${parsed.search}`;
      if (parsed.pathname === "/rate_limit") {
        return json({ resources: { core: { remaining, limit, reset } } });
      }
      const route = routes[path];
      if (route === undefined) return json({ message: "Not Found" }, 404);
      if (typeof route === "function") return route(init);
      if (typeof route === "string") return new Response(route, { status: 200 });
      return json(route);
    } finally {
      inFlight -= 1;
    }
  }

  return {
    fetch,
    calls,
    get maxInFlight() {
      return maxInFlight;
    },
    /** Calls that count against the rate limit. */
    get counted() {
      return calls.filter((c) => !c.url.endsWith("/rate_limit")).length;
    },
  };
}

export function json(body, status = 200, headers = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", ...headers },
  });
}
