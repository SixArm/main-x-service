// The BFF proxy forwards a mutating request only with CSRF proof
// (agents/share/authentication-sessions.md §4; AUD-M2), and the browser
// client sends that proof.

import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DELETE,
  GET,
  PATCH,
  POST,
  PUT,
} from "../../src/routes/api/proxy/[...path]/+server";
import { ApiClient } from "../../src/lib/api/client";

type Handler = (event: unknown) => Promise<Response>;

function event(opts: {
  method: string;
  cookie?: string;
  header?: string;
  origin?: string;
}) {
  const headers = new Headers();
  if (opts.header) headers.set("x-csrf-token", opts.header);
  if (opts.origin) headers.set("origin", opts.origin);
  const request = new Request("http://app.test/api/proxy/api/x", {
    method: opts.method,
    headers,
  });
  const fetch = vi.fn(async () => new Response(null, { status: 200 }));
  return {
    request,
    params: { path: "api/x" },
    url: new URL(request.url),
    locals: { sessionId: null },
    cookies: { get: () => opts.cookie },
    fetch,
  };
}

describe("proxy CSRF gate", () => {
  for (const [method, handler] of Object.entries({
    POST,
    PUT,
    PATCH,
    DELETE,
  }) as unknown as [string, Handler][]) {
    it(`refuses a ${method} without matching proof`, async () => {
      for (const proof of [
        {},
        { cookie: "a" },
        { header: "a" },
        { cookie: "a", header: "b" },
        { cookie: "a", header: "a", origin: "http://evil.test" },
      ]) {
        const e = event({ method, ...proof });
        const response = await handler(e);
        expect(response.status, JSON.stringify(proof)).toBe(403);
        expect(e.fetch).not.toHaveBeenCalled();
      }
    });

    it(`forwards a ${method} with matching proof`, async () => {
      const e = event({
        method,
        cookie: "a",
        header: "a",
        origin: "http://app.test",
      });
      expect((await handler(e)).status).toBe(200);
      expect(e.fetch).toHaveBeenCalledOnce();
    });
  }

  it("does not ask a GET for proof", async () => {
    const e = event({ method: "GET" });
    expect((await (GET as unknown as Handler)(e)).status).toBe(200);
  });
});

describe("browser client", () => {
  afterEach(() => vi.restoreAllMocks());

  async function sent(method: "GET" | "POST") {
    // Stubbed: jsdom's http origin would refuse a `__Host-` cookie.
    vi.spyOn(document, "cookie", "get").mockReturnValue(
      "other=1; __Host-mxi_csrf=tok",
    );
    const fetch = vi.fn(async () => Response.json({}));
    const client = new ApiClient({
      baseUrl: "http://app.test",
      fetch: fetch as unknown as typeof globalThis.fetch,
    });
    if (method === "POST") await client.post("/api/x", {});
    else await client.get("/api/x");
    const init = (fetch.mock.calls[0] as unknown[])[1] as RequestInit;
    return new Headers(init.headers).get("x-csrf-token");
  }

  it("echoes the CSRF cookie on a mutating request only", async () => {
    expect(await sent("POST")).toBe("tok");
    vi.restoreAllMocks();
    expect(await sent("GET")).toBeNull();
  });
});
