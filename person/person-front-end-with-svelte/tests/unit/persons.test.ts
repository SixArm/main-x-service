// Unit tests for PersonRepository: that each method hits the right
// endpoint/verb, and that search response normalization handles every
// response shape. Uses an injected fake fetch (no network).
import { describe, expect, it } from "vitest";
import { ApiClient } from "../../src/lib/api/client";
import { PersonRepository } from "../../src/lib/api/persons";
import type {
  EntityLink,
  MatchResult,
  Person,
  ReviewQueueItem,
} from "../../src/lib/api/types";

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

// Reusable fixture person returned by the mocked endpoints.
const samplePerson: Person = {
  id: "p1",
  name: { family: "Smith", given: ["John"] },
  gender: "male",
  birth_date: "1980-01-15",
  active: true,
};

// Reusable fixture cross-service edge (the `same_identity` backbone).
const sampleLink: EntityLink = {
  id: "l1",
  from_ref: "person:p1",
  kind: "same_identity",
  to_ref: "worker:0c4f1e2a-0000-4000-8000-000000000000",
  role: null,
  confidence: 1.0,
  provenance: "operator",
  valid_from: null,
  valid_to: null,
};

// Reusable fixture review-queue row, matching the service's wire shape
// (note `provenance`, which is never null server-side).
const sampleReviewItem: ReviewQueueItem = {
  id: "r1",
  person_id_a: "aaaaaaaa-0000-4000-8000-000000000001",
  person_id_b: "bbbbbbbb-0000-4000-8000-000000000002",
  match_score: 0.91,
  match_quality: "probable",
  detection_method: "batch_deduplication",
  score_breakdown: { name_score: 0.94, birth_date_score: 1.0 },
  status: "pending",
  provenance: "operator",
  reviewed_by: null,
  created_at: "2026-08-04T09:00:00Z",
  reviewed_at: null,
};

describe("PersonRepository", () => {
  // Pins: create() POSTs the person body to /api/persons and returns the
  // created record (with server-assigned id).
  it("POSTs to /api/persons on create", async () => {
    let capturedBody = "";
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedBody = init?.body as string;
        return jsonResponse(samplePerson);
      }),
    });
    const repo = new PersonRepository(client);
    const result = await repo.create({
      name: samplePerson.name,
      gender: "male",
    });
    expect(capturedUrl).toContain("/api/persons");
    expect(JSON.parse(capturedBody)).toMatchObject({
      name: { family: "Smith" },
    });
    expect(result.id).toBe("p1");
  });

  // Pins: masked() GETs the dedicated /masked endpoint (T-19) rather than
  // asking the plain detail endpoint to redact client-side — the server
  // decides what is sensitive, not this repository.
  // Pins: exportGdpr() GETs the dedicated /export endpoint (T-20) and
  // hands back the service-defined payload untouched — the page saves
  // it as a file, it never interprets it.
  it("GETs /api/persons/{id}/export on exportGdpr()", async () => {
    let capturedUrl = "";
    let capturedMethod = "";
    const payload = {
      subject: "p1",
      exported_at: "2026-09-03T00:00:00Z",
      records: [],
    };
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedMethod = init?.method ?? "GET";
        return jsonResponse(payload);
      }),
    });
    const repo = new PersonRepository(client);
    const result = await repo.exportGdpr("p1");
    expect(capturedUrl).toContain("/api/persons/p1/export");
    expect(capturedMethod).toBe("GET");
    expect(result).toEqual(payload);
  });

  it("GETs /api/persons/{id}/masked on masked()", async () => {
    let capturedUrl = "";
    let capturedMethod = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedMethod = init?.method ?? "GET";
        return jsonResponse({ ...samplePerson, tax_id: null });
      }),
    });
    const repo = new PersonRepository(client);
    const result = await repo.masked("p1");
    expect(capturedUrl).toContain("/api/persons/p1/masked");
    expect(capturedMethod).toBe("GET");
    expect(result.id).toBe("p1");
  });

  // Pins: a bare-array search payload is normalized to {items, total, next}
  // with total derived from the array length.
  it("normalises bare-array search responses to {items, total, next}", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () => jsonResponse([samplePerson])),
    });
    const repo = new PersonRepository(client);
    const result = await repo.search({ q: "Smith" });
    expect(result.items).toHaveLength(1);
    expect(result.total).toBe(1);
    expect(result.next).toBeNull();
  });

  // Pins: an {items,total} payload preserves the server-supplied total
  // (rather than recomputing it from the page length).
  it("normalises {items,total} search responses unchanged", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () =>
        jsonResponse({ items: [samplePerson], total: 42 }),
      ),
    });
    const repo = new PersonRepository(client);
    const result = await repo.search({ q: "Smith" });
    expect(result.total).toBe(42);
    expect(result.next).toBeNull();
  });

  it("list() and nextPage() follow Link rel=next without offset", async () => {
    const capturedUrls: string[] = [];
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input) => {
        const url = String(input);
        capturedUrls.push(url);
        if (capturedUrls.length === 1) {
          return new Response(JSON.stringify([samplePerson]), {
            status: 200,
            headers: {
              "content-type": "application/json",
              link: '</api/persons?limit=1&cursor=tok1>; rel="next"',
            },
          });
        }
        return jsonResponse([{ ...samplePerson, id: "p2" }]);
      }),
    });
    const repo = new PersonRepository(client);
    const first = await repo.list({ limit: 1 });
    expect(first.items).toHaveLength(1);
    expect(first.next).toBe("/api/persons?limit=1&cursor=tok1");
    expect(capturedUrls[0]).toBe("http://test/api/persons?limit=1");

    const second = await repo.nextPage(first.next!);
    expect(second.items[0]?.id).toBe("p2");
    expect(second.next).toBeNull();
    expect(capturedUrls[1]).toBe(
      "http://test/api/persons?limit=1&cursor=tok1",
    );
  });

  it("listReviewQueuePage() and nextReviewQueuePage() expose Link rel=next", async () => {
    const capturedUrls: string[] = [];
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input) => {
        capturedUrls.push(String(input));
        if (capturedUrls.length === 1) {
          return new Response(
            JSON.stringify({ items: [sampleReviewItem], total: 2 }),
            {
              status: 200,
              headers: {
                "content-type": "application/json",
                link: '</api/persons/review-queue?limit=1&cursor=rq1>; rel="next"',
              },
            },
          );
        }
        return jsonResponse({
          items: [{ ...sampleReviewItem, id: "r2" }],
          total: 2,
        });
      }),
    });
    const repo = new PersonRepository(client);
    const page1 = await repo.listReviewQueuePage({ limit: 1 });
    expect(page1.next).toBe("/api/persons/review-queue?limit=1&cursor=rq1");
    const page2 = await repo.nextReviewQueuePage(page1.next!);
    expect(page2.items[0]?.id).toBe("r2");
    expect(page2.next).toBeNull();
    expect(capturedUrls[1]).toBe(
      "http://test/api/persons/review-queue?limit=1&cursor=rq1",
    );
  });

  // ─── Match / duplicate detection ───────────────────────────────

  // Pins the shape the live service actually returns (found via
  // PRO-P4's live-integration run: `/persons/match` rendered no
  // results at all because this method returned the raw `{matches,
  // total}` envelope object where a `MatchResult[]` was expected).
  const sampleMatch: MatchResult = {
    person: samplePerson,
    score: 1.0,
    quality: "certain",
  };

  it("unwraps {matches, total} from POST /api/persons/match", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () =>
        jsonResponse({ matches: [sampleMatch], total: 1 }),
      ),
    });
    const repo = new PersonRepository(client);
    const result = await repo.match({ name: { family: "Smith" } });
    expect(result).toEqual([sampleMatch]);
  });

  it("accepts a bare-array /api/persons/match response too", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () => jsonResponse([sampleMatch])),
    });
    const repo = new PersonRepository(client);
    const result = await repo.match({ name: { family: "Smith" } });
    expect(result).toEqual([sampleMatch]);
  });

  it("unwraps {has_duplicates, potential_matches} from POST /api/persons/check-duplicates", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () =>
        jsonResponse({
          has_duplicates: true,
          potential_matches: [sampleMatch],
        }),
      ),
    });
    const repo = new PersonRepository(client);
    const result = await repo.checkDuplicates({ name: samplePerson.name });
    expect(result).toEqual([sampleMatch]);
  });

  // ─── Cross-service links ────────────────────────────────────────

  // Pins: listLinks GETs the per-person links collection and returns the
  // bare array.
  it("GETs /api/persons/{id}/links on listLinks", async () => {
    let capturedUrl = "";
    let capturedMethod = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedMethod = init?.method ?? "";
        return jsonResponse([sampleLink]);
      }),
    });
    const repo = new PersonRepository(client);
    const links = await repo.listLinks("p1");
    expect(capturedMethod).toBe("GET");
    expect(capturedUrl).toContain("/api/persons/p1/links");
    expect(links).toHaveLength(1);
    expect(links[0]?.to_ref).toBe(sampleLink.to_ref);
  });

  // Pins: createLink POSTs the edge body to the same collection and
  // returns the stored edge.
  it("POSTs the edge body to /api/persons/{id}/links on createLink", async () => {
    let capturedUrl = "";
    let capturedMethod = "";
    let capturedBody = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedMethod = init?.method ?? "";
        capturedBody = init?.body as string;
        return jsonResponse(sampleLink);
      }),
    });
    const repo = new PersonRepository(client);
    const created = await repo.createLink("p1", {
      kind: "same_identity",
      to_ref: sampleLink.to_ref,
    });
    expect(capturedMethod).toBe("POST");
    expect(capturedUrl).toContain("/api/persons/p1/links");
    expect(JSON.parse(capturedBody)).toEqual({
      kind: "same_identity",
      to_ref: sampleLink.to_ref,
    });
    expect(created.id).toBe("l1");
  });

  // Pins: deleteLink DELETEs the edge-scoped path. The service answers
  // 200 with an empty payload rather than 204, so the method must
  // tolerate a body it does not read.
  it("DELETEs /api/persons/{id}/links/{linkId} on deleteLink", async () => {
    let capturedUrl = "";
    let capturedMethod = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedMethod = init?.method ?? "";
        return jsonResponse({});
      }),
    });
    const repo = new PersonRepository(client);
    await expect(repo.deleteLink("p1", "l1")).resolves.toBeUndefined();
    expect(capturedMethod).toBe("DELETE");
    expect(capturedUrl).toContain("/api/persons/p1/links/l1");
  });

  // ─── Review queue ───────────────────────────────────────────────

  // Pins: a bare call sends no query string at all, so the endpoint
  // applies its own defaults (every status, limit 100) — passing
  // `status=` explicitly would be a 422, since there is no "all" token.
  it("GETs /api/persons/review-queue with no query when given no options", async () => {
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input) => {
        capturedUrl = String(input);
        return jsonResponse({ items: [sampleReviewItem], total: 1 });
      }),
    });
    const repo = new PersonRepository(client);
    const items = await repo.listReviewQueue();
    expect(capturedUrl).toContain("/api/persons/review-queue");
    expect(new URL(capturedUrl).search).toBe("");
    // The response object's `items` array is unwrapped for the caller.
    expect(items).toHaveLength(1);
    expect(items[0]?.provenance).toBe("operator");
  });

  // Pins: both filters reach the wire under the names the service reads.
  it("passes status and limit through to the query string", async () => {
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input) => {
        capturedUrl = String(input);
        return jsonResponse({ items: [], total: 0 });
      }),
    });
    const repo = new PersonRepository(client);
    await repo.listReviewQueue({ status: "pending", limit: 25 });
    const url = new URL(capturedUrl);
    expect(url.pathname).toContain("/api/persons/review-queue");
    expect(url.searchParams.get("status")).toBe("pending");
    expect(url.searchParams.get("limit")).toBe("25");
  });

  // Pins: an absent field is omitted rather than sent as the string
  // "undefined", which the service would reject as an unknown status.
  it("omits an absent status while still sending limit", async () => {
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input) => {
        capturedUrl = String(input);
        return jsonResponse({ items: [], total: 0 });
      }),
    });
    const repo = new PersonRepository(client);
    await repo.listReviewQueue({ limit: 500 });
    const url = new URL(capturedUrl);
    expect(url.searchParams.has("status")).toBe(false);
    expect(url.searchParams.get("limit")).toBe("500");
  });

  // Pins: the decision body's field is `status` (not `decision`), and
  // `reviewed_by` is never sent — the service takes the reviewer from
  // the caller's token.
  it("POSTs {status} to the decision endpoint", async () => {
    let capturedUrl = "";
    let capturedMethod = "";
    let capturedBody = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedMethod = init?.method ?? "";
        capturedBody = init?.body as string;
        return jsonResponse({ ...sampleReviewItem, status: "confirmed" });
      }),
    });
    const repo = new PersonRepository(client);
    const decided = await repo.decideReview("r1", "confirmed");
    expect(capturedMethod).toBe("POST");
    expect(capturedUrl).toContain("/api/persons/review-queue/r1/decision");
    expect(JSON.parse(capturedBody)).toEqual({ status: "confirmed" });
    expect(decided.status).toBe("confirmed");
  });

  // Pins: a 422 from the link endpoint surfaces the server's own reason
  // (the message the panel shows inline), not a generic failure.
  it("surfaces the server's 422 reason from createLink", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () =>
        jsonResponse(
          {
            type: "about:blank",
            detail:
              "edge kind `same_identity` does not permit person → organization",
            code: "validation",
          },
          422,
        ),
      ),
    });
    const repo = new PersonRepository(client);
    await expect(
      repo.createLink("p1", {
        kind: "same_identity",
        to_ref: "organization:x",
      }),
    ).rejects.toThrow(/does not permit person/);
  });

  // T-31: the audit page's "load more" control has no server-side
  // offset/cursor to drive it (the service's `AuditLogQuery` only ever
  // takes `limit`), so paging works by re-requesting with a **larger**
  // `limit` each time. Pins the request shape that behaviour depends
  // on: the endpoint hit, and that a bigger requested limit reaches the
  // wire as a bigger `limit` query value — not silently capped or lost.
  it("sends a larger limit on a subsequent audit() call (the 'load more' shape)", async () => {
    const capturedLimits: string[] = [];
    let capturedPathname = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input) => {
        const url = new URL(String(input));
        capturedPathname = url.pathname;
        capturedLimits.push(url.searchParams.get("limit") ?? "");
        return jsonResponse([]);
      }),
    });
    const repo = new PersonRepository(client);

    await repo.audit("p1", 100);
    await repo.audit("p1", 200);

    expect(capturedPathname).toContain("/api/persons/p1/audit");
    expect(capturedLimits).toEqual(["100", "200"]);
  });
});
