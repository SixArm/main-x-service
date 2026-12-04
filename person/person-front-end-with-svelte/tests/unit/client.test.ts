// Unit tests for the low-level ApiClient: bare JSON successes, RFC 9457
// problem errors, query-string building, and 204 handling. Uses an injected
// fake fetch so no network is involved.
import { afterEach, describe, expect, it } from "vitest";
import { ApiClient, ApiError, nextLink } from "../../src/lib/api/client";

// Cast a plain async function to the `fetch` type so it can be injected.
function mockFetch(
  impl: (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>,
) {
  return impl as unknown as typeof fetch;
}

// Build a JSON Response with the given body/status for the fake fetch.
function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

describe("ApiClient", () => {
  // Pins: a success is the bare JSON body.
  it("returns the bare body on success", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:8080",
      fetch: mockFetch(async () => jsonResponse({ id: "abc" })),
    });
    const data = await client.get<{ id: string }>("/api/persons/abc");
    expect(data).toEqual({ id: "abc" });
  });

  // Pins: a non-2xx status throws ApiError carrying the problem's code/detail.
  it("throws ApiError with the parsed problem on non-2xx", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:8080",
      fetch: mockFetch(async () =>
        jsonResponse(
          { type: "about:blank", detail: "missing", code: "not_found" },
          404,
        ),
      ),
    });
    await expect(client.get("/api/persons/missing")).rejects.toMatchObject({
      name: "ApiError",
      status: 404,
      code: "not_found",
      message: "missing",
    });
  });

  // Pins: a problem with no detail (a 500) is reported by its title.
  it("falls back to the problem's title when it has no detail", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:8080",
      fetch: mockFetch(async () =>
        jsonResponse(
          {
            type: "about:blank",
            title: "Internal Server Error",
            status: 500,
            code: "internal_server_error",
          },
          500,
        ),
      ),
    });
    await expect(client.get("/api/persons/abc")).rejects.toMatchObject({
      status: 500,
      code: "internal_server_error",
      message: "Internal Server Error",
    });
  });

  // Pins: 409 sets isConflict and exposes the problem's `errors` as
  // `details`, which the create flow reads to show duplicate candidates.
  it("exposes ApiError.isConflict for 409 duplicate detection", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:8080",
      fetch: mockFetch(async () =>
        jsonResponse(
          {
            type: "about:blank",
            detail: "dup",
            code: "duplicate_detected",
            errors: [],
          },
          409,
        ),
      ),
    });
    try {
      await client.post("/api/persons", { body: {} });
      throw new Error("should have thrown");
    } catch (err) {
      expect(err).toBeInstanceOf(ApiError);
      expect((err as ApiError).isConflict).toBe(true);
      expect((err as ApiError).details).toEqual([]);
    }
  });

  // Pins: query params are appended, and undefined/null values are omitted
  // entirely (so optional params don't leak empty keys into the URL).
  it("appends query string parameters and skips nullish values", async () => {
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://localhost:8080/",
      fetch: mockFetch(async (input) => {
        capturedUrl = String(input);
        return jsonResponse([]);
      }),
    });
    await client.get("/api/persons/search", {
      query: { q: "Smith", limit: 10, fuzzy: true, mask_sensitive: undefined },
    });
    expect(capturedUrl).toContain("q=Smith");
    expect(capturedUrl).toContain("limit=10");
    expect(capturedUrl).toContain("fuzzy=true");
    expect(capturedUrl).not.toContain("mask_sensitive");
  });

  // Regression (2026-08-03): a base URL that itself has a path segment —
  // the BFF proxy, `<origin>/api/proxy` — must keep that segment. An
  // earlier version resolved an absolute-path `path` (one starting with
  // `/`) as a host-relative reference, which per the URL spec replaces
  // the base URL's entire path rather than appending to it, silently
  // discarding `/api/proxy` from every request in every BFF-proxied
  // front-end in the family.
  it("keeps the base URL's own path segment (a BFF proxy prefix)", async () => {
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://localhost:5173/api/proxy",
      fetch: mockFetch(async (input) => {
        capturedUrl = String(input);
        return jsonResponse({});
      }),
    });
    await client.get("/api/persons/abc");
    expect(capturedUrl).toBe("http://localhost:5173/api/proxy/api/persons/abc");
  });

  // Pins: a 204 (e.g. DELETE) resolves to undefined without parsing a body.
  it("returns undefined for 204 No Content", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:8080",
      fetch: mockFetch(async () => new Response(null, { status: 204 })),
    });
    const result = await client.delete("/api/persons/abc");
    expect(result).toBeUndefined();
  });
});

// CSRF double-submit: mutating requests echo the browser-readable
// `__Host-mxi_csrf` cookie in an `X-CSRF-Token` header (jsdom gives every
// test a real `document.cookie`, so this exercises the actual browser
// code path rather than a stub). The `__Host-` prefix requires a secure
// (https) origin to actually stick, which is why `vite.config.ts` points
// jsdom's testURL at `https://` — see the comment there.
describe("ApiClient CSRF header", () => {
  afterEach(() => {
    // Clear the cookie between tests (jsdom's `document.cookie` persists
    // across tests in the same file otherwise).
    document.cookie =
      "__Host-mxi_csrf=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/; Secure";
  });

  it("attaches X-CSRF-Token on POST when the cookie is present", async () => {
    document.cookie = "__Host-mxi_csrf=tok-abc; path=/; Secure";
    let capturedHeaders: Headers | undefined;
    const client = new ApiClient({
      baseUrl: "http://localhost:5173/api/proxy",
      fetch: mockFetch(async (_input, init) => {
        capturedHeaders = new Headers(init?.headers);
        return jsonResponse({});
      }),
    });
    await client.post("/api/persons", { body: {} });
    expect(capturedHeaders?.get("x-csrf-token")).toBe("tok-abc");
  });

  it("does not attach X-CSRF-Token on GET even when the cookie is present", async () => {
    document.cookie = "__Host-mxi_csrf=tok-abc; path=/; Secure";
    let capturedHeaders: Headers | undefined;
    const client = new ApiClient({
      baseUrl: "http://localhost:5173/api/proxy",
      fetch: mockFetch(async (_input, init) => {
        capturedHeaders = new Headers(init?.headers);
        return jsonResponse({});
      }),
    });
    await client.get("/api/persons/abc");
    expect(capturedHeaders?.has("x-csrf-token")).toBe(false);
  });

  it("omits X-CSRF-Token on POST when no cookie is set", async () => {
    let capturedHeaders: Headers | undefined;
    const client = new ApiClient({
      baseUrl: "http://localhost:5173/api/proxy",
      fetch: mockFetch(async (_input, init) => {
        capturedHeaders = new Headers(init?.headers);
        return jsonResponse({});
      }),
    });
    await client.post("/api/persons", { body: {} });
    expect(capturedHeaders?.has("x-csrf-token")).toBe(false);
  });
});

describe("nextLink and getWithLink", () => {
  it("extracts same-origin rel=next paths and rejects external/scheme-relative targets", () => {
    expect(nextLink(null)).toBeNull();
    expect(
      nextLink('</api/persons?limit=10&cursor=abc>; rel="next"'),
    ).toBe("/api/persons?limit=10&cursor=abc");
    expect(
      nextLink('</api/persons?cursor=first>; rel="prev", </api/persons?cursor=second>; rel=next'),
    ).toBe("/api/persons?cursor=second");
    expect(nextLink('<https://evil.example/steal>; rel="next"')).toBeNull();
    expect(nextLink('<//evil.example/steal>; rel="next"')).toBeNull();
  });

  it("returns data and parsed next link from getWithLink", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:5173/api/proxy",
      fetch: mockFetch(async () =>
        new Response(JSON.stringify([{ id: "p1" }]), {
          status: 200,
          headers: {
            "content-type": "application/json",
            link: '</api/persons?limit=1&cursor=c2>; rel="next"',
          },
        }),
      ),
    });
    const res = await client.getWithLink<Array<{ id: string }>>("/api/persons", {
      query: { limit: 1 },
    });
    expect(res.data).toEqual([{ id: "p1" }]);
    expect(res.next).toBe("/api/persons?limit=1&cursor=c2");
  });
});
