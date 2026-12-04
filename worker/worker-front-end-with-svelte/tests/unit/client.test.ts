// Unit tests for ApiClient: bare JSON successes, RFC 9457 problem errors
// mapped to ApiError, query-string building, and 204 handling. All use an
// injected fetch, so no network or running service is required.
import { afterEach, describe, expect, it } from "vitest";
import { ApiClient, ApiError, nextLink } from "../../src/lib/api/client";

// Cast a plain async impl to the structural `fetch` type for injection.
function mockFetch(
  impl: (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>,
) {
  return impl as unknown as typeof fetch;
}

// Build a JSON Response with the given body and status for the mock fetch.
function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

describe("ApiClient", () => {
  // Pins: a 2xx success is the bare JSON body.
  it("returns the bare body on success", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:8080",
      fetch: mockFetch(async () => jsonResponse({ id: "abc" })),
    });
    const data = await client.get<{ id: string }>("/api/workers/abc");
    expect(data).toEqual({ id: "abc" });
  });

  // Pins: a non-2xx response maps the problem onto ApiError's
  // status/code/message.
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
    await expect(client.get("/api/workers/missing")).rejects.toMatchObject({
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
    await expect(client.get("/api/workers/abc")).rejects.toMatchObject({
      status: 500,
      code: "internal_server_error",
      message: "Internal Server Error",
    });
  });

  // Pins: a 409 sets isConflict and carries the problem's `errors` (the
  // duplicate candidates) through as `details` — the basis of the new-worker dedup flow.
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
      await client.post("/api/workers", { body: {} });
      throw new Error("should have thrown");
    } catch (err) {
      expect(err).toBeInstanceOf(ApiError);
      expect((err as ApiError).isConflict).toBe(true);
      expect((err as ApiError).details).toEqual([]);
    }
  });

  // Pins: query params are appended, and undefined/null values are omitted
  // rather than serialized as the literal string "undefined".
  it("appends query string parameters and skips nullish values", async () => {
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://localhost:8080/",
      fetch: mockFetch(async (input) => {
        capturedUrl = String(input);
        return jsonResponse([]);
      }),
    });
    await client.get("/api/workers/search", {
      query: { q: "Smith", limit: 10, fuzzy: true, mask_sensitive: undefined },
    });
    expect(capturedUrl).toContain("q=Smith");
    expect(capturedUrl).toContain("limit=10");
    expect(capturedUrl).toContain("fuzzy=true");
    expect(capturedUrl).not.toContain("mask_sensitive");
  });

  // Pins: a 204 (e.g. DELETE) resolves to undefined without trying to parse
  // an empty body.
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
    await client.get("/api/workers/abc");
    expect(capturedUrl).toBe("http://localhost:5173/api/proxy/api/workers/abc");
  });

  it("returns undefined for 204 No Content", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:8080",
      fetch: mockFetch(async () => new Response(null, { status: 204 })),
    });
    const result = await client.delete("/api/workers/abc");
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
    await client.post("/api/workers", { body: {} });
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
    await client.get("/api/workers/abc");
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
    await client.post("/api/workers", { body: {} });
    expect(capturedHeaders?.has("x-csrf-token")).toBe(false);
  });
});

describe("nextLink and getWithLink", () => {
  it("extracts same-origin rel=next paths and rejects external/scheme-relative targets", () => {
    expect(nextLink(null)).toBeNull();
    expect(
      nextLink('</api/workers?limit=10&cursor=abc>; rel="next"'),
    ).toBe("/api/workers?limit=10&cursor=abc");
    expect(
      nextLink('</api/workers?cursor=first>; rel="prev", </api/workers?cursor=second>; rel=next'),
    ).toBe("/api/workers?cursor=second");
    expect(nextLink('<https://evil.example/steal>; rel="next"')).toBeNull();
    expect(nextLink('<//evil.example/steal>; rel="next"')).toBeNull();
  });

  it("returns data and parsed next link from getWithLink", async () => {
    const client = new ApiClient({
      baseUrl: "http://localhost:5173/api/proxy",
      fetch: mockFetch(async () =>
        new Response(JSON.stringify([{ id: "w1" }]), {
          status: 200,
          headers: {
            "content-type": "application/json",
            link: '</api/workers?limit=1&cursor=c2>; rel="next"',
          },
        }),
      ),
    });
    const res = await client.getWithLink<Array<{ id: string }>>("/api/workers", {
      query: { limit: 1 },
    });
    expect(res.data).toEqual([{ id: "w1" }]);
    expect(res.next).toBe("/api/workers?limit=1&cursor=c2");
  });
});
