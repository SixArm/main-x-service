// Unit tests for WorkerRepository: that it targets the right endpoints and
// normalizes the two possible search response shapes. Uses an injected
// fetch, so no running service is needed.
import { describe, expect, it } from "vitest";
import { ApiClient } from "../../src/lib/api/client";
import { WorkerRepository } from "../../src/lib/api/workers";
import type { EntityLink, Worker } from "../../src/lib/api/types";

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

// Minimal valid Worker reused across cases.
const sampleWorker: Worker = {
  id: "p1",
  name: { family: "Smith", given: ["John"] },
  gender: "male",
  birth_date: "1980-01-15",
  active: true,
};

// A cross-service `same_identity` edge (worker → person), as the service's
// `LinkView` serialises it.
const personRef = "person:0c4f1e2a-0000-4000-8000-000000000000";
const sampleLink: EntityLink = {
  id: "e1",
  from_ref: "worker:p1",
  kind: "same_identity",
  to_ref: personRef,
  role: null,
  confidence: 1,
  provenance: "operator",
  valid_from: null,
  valid_to: null,
};

describe("WorkerRepository", () => {
  // Pins: create() POSTs the worker body to /api/workers and returns the
  // unwrapped created record.
  // Pins: exportGdpr() GETs the dedicated /export endpoint (T-20) and
  // hands back the service-defined payload untouched — the page saves
  // it as a file, it never interprets it.
  it("GETs /api/workers/{id}/export on exportGdpr()", async () => {
    let capturedUrl = "";
    let capturedMethod = "";
    const payload = {
      subject: "x1",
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
    const repo = new WorkerRepository(client);
    const result = await repo.exportGdpr("x1");
    expect(capturedUrl).toContain("/api/workers/x1/export");
    expect(capturedMethod).toBe("GET");
    expect(result).toEqual(payload);
  });

  it("POSTs to /api/workers on create", async () => {
    let capturedBody = "";
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedBody = init?.body as string;
        return jsonResponse(sampleWorker);
      }),
    });
    const repo = new WorkerRepository(client);
    const result = await repo.create({
      name: sampleWorker.name,
      gender: "male",
    });
    expect(capturedUrl).toContain("/api/workers");
    expect(JSON.parse(capturedBody)).toMatchObject({
      name: { family: "Smith" },
    });
    expect(result.id).toBe("p1");
  });

  // Pins: masked() GETs the dedicated /masked endpoint (T-19) rather than
  // asking the plain detail endpoint to redact client-side — the server
  // decides what is sensitive, not this repository.
  it("GETs /api/workers/{id}/masked on masked()", async () => {
    let capturedUrl = "";
    let capturedMethod = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input, init) => {
        capturedUrl = String(input);
        capturedMethod = init?.method ?? "GET";
        return jsonResponse({ ...sampleWorker, tax_id: null });
      }),
    });
    const repo = new WorkerRepository(client);
    const result = await repo.masked("p1");
    expect(capturedUrl).toContain("/api/workers/p1/masked");
    expect(capturedMethod).toBe("GET");
    expect(result.id).toBe("p1");
  });

  // Pins: a bare-array search payload becomes { items, total, next } with total
  // derived from array length.
  it("normalises bare-array search responses to {items, total, next}", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () => jsonResponse([sampleWorker])),
    });
    const repo = new WorkerRepository(client);
    const result = await repo.search({ q: "Smith" });
    expect(result.items).toHaveLength(1);
    expect(result.total).toBe(1);
    expect(result.next).toBeNull();
  });

  // Pins: an already-{workers,total} payload passes its `total` through
  // untouched (here 42, not the item count of 1). `workers` is the real
  // service field name; this stub used to say `items`, matching the
  // client's own bug rather than the service.
  it("normalises {workers,total} search responses unchanged", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () =>
        jsonResponse({ workers: [sampleWorker], total: 42 }),
      ),
    });
    const repo = new WorkerRepository(client);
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
          return new Response(JSON.stringify([sampleWorker]), {
            status: 200,
            headers: {
              "content-type": "application/json",
              link: '</api/workers?limit=1&cursor=tok1>; rel="next"',
            },
          });
        }
        return jsonResponse([{ ...sampleWorker, id: "p2" }]);
      }),
    });
    const repo = new WorkerRepository(client);
    const first = await repo.list({ limit: 1 });
    expect(first.items).toHaveLength(1);
    expect(first.next).toBe("/api/workers?limit=1&cursor=tok1");
    expect(capturedUrls[0]).toBe("http://test/api/workers?limit=1");

    const second = await repo.nextPage(first.next!);
    expect(second.items[0]?.id).toBe("p2");
    expect(second.next).toBeNull();
    expect(capturedUrls[1]).toBe(
      "http://test/api/workers?limit=1&cursor=tok1",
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
            JSON.stringify({
              items: [
                {
                  id: "r1",
                  worker_id_a: "aaaaaaaa-0000-4000-8000-000000000001",
                  worker_id_b: "bbbbbbbb-0000-4000-8000-000000000002",
                  match_score: 0.91,
                  match_quality: "probable",
                  detection_method: "batch_deduplication",
                  score_breakdown: { name_score: 0.94 },
                  status: "pending",
                  reviewed_by: null,
                  created_at: "2026-08-04T09:00:00Z",
                  reviewed_at: null,
                },
              ],
              total: 2,
            }),
            {
              status: 200,
              headers: {
                "content-type": "application/json",
                link: '</api/workers/review-queue?limit=1&cursor=rq1>; rel="next"',
              },
            },
          );
        }
        return jsonResponse({
          items: [
            {
              id: "r2",
              worker_id_a: "aaaaaaaa-0000-4000-8000-000000000003",
              worker_id_b: "bbbbbbbb-0000-4000-8000-000000000004",
              match_score: 0.85,
              match_quality: "possible",
              detection_method: "batch_deduplication",
              score_breakdown: { name_score: 0.85 },
              status: "pending",
              reviewed_by: null,
              created_at: "2026-08-04T09:01:00Z",
              reviewed_at: null,
            },
          ],
          total: 2,
        });
      }),
    });
    const repo = new WorkerRepository(client);
    const page1 = await repo.listReviewQueuePage({ limit: 1 });
    expect(page1.next).toBe("/api/workers/review-queue?limit=1&cursor=rq1");
    const page2 = await repo.nextReviewQueuePage(page1.next!);
    expect(page2.items[0]?.id).toBe("r2");
    expect(page2.next).toBeNull();
    expect(capturedUrls[1]).toBe(
      "http://test/api/workers/review-queue?limit=1&cursor=rq1",
    );
  });

  // T-30: `phonetic` reaches the wire exactly as `fuzzy` does
  // (`src/lib/api/workers.ts` maps both `SearchOptions` fields straight
  // through to the `/api/workers/search` query string) — previously
  // only `fuzzy` had coverage, so a typo in the `phonetic` mapping
  // would have gone unnoticed.
  it("reaches the wire with phonetic=true, same as fuzzy", async () => {
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input) => {
        capturedUrl = String(input);
        return jsonResponse([sampleWorker]);
      }),
    });
    const repo = new WorkerRepository(client);
    await repo.search({ q: "Smith", fuzzy: true, phonetic: true });
    expect(capturedUrl).toContain("phonetic=true");
    expect(capturedUrl).toContain("fuzzy=true");
  });

  // Pins: the cross-service link endpoints — URL, method, and that the
  // bare body is what the caller receives.
  it("GETs the links sub-resource on listLinks", async () => {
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
    const repo = new WorkerRepository(client);
    const links = await repo.listLinks("p1");
    expect(capturedMethod).toBe("GET");
    expect(capturedUrl).toContain("/api/workers/p1/links");
    expect(links).toHaveLength(1);
    expect(links[0]?.to_ref).toBe(personRef);
  });

  // Pins: createLink POSTs the edge body to the worker's links collection.
  it("POSTs the edge body on createLink", async () => {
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
    const repo = new WorkerRepository(client);
    const created = await repo.createLink("p1", {
      kind: "same_identity",
      to_ref: personRef,
      confidence: 1,
    });
    expect(capturedMethod).toBe("POST");
    expect(capturedUrl).toContain("/api/workers/p1/links");
    expect(JSON.parse(capturedBody)).toMatchObject({
      kind: "same_identity",
      to_ref: personRef,
      confidence: 1,
    });
    expect(created.id).toBe("e1");
  });

  // Pins: deleteLink DELETEs the per-edge path and tolerates the
  // service's empty `{}` body (there is nothing to read).
  it("DELETEs the per-link path on deleteLink", async () => {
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
    const repo = new WorkerRepository(client);
    await expect(repo.deleteLink("p1", "e1")).resolves.toBeUndefined();
    expect(capturedMethod).toBe("DELETE");
    expect(capturedUrl).toContain("/api/workers/p1/links/e1");
  });

  // Pins: a 422 from the edge validator surfaces as an ApiError carrying
  // the service's human-readable reason, which the panel shows inline.
  it("surfaces a 422 edge-validation reason from createLink", async () => {
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async () =>
        jsonResponse(
          {
            type: "about:blank",
            detail:
              "edge kind `same_identity` does not permit worker → organization",
            code: "validation",
          },
          422,
        ),
      ),
    });
    const repo = new WorkerRepository(client);
    await expect(
      repo.createLink("p1", {
        kind: "same_identity",
        to_ref: "organization:x",
      }),
    ).rejects.toMatchObject({ status: 422, code: "validation" });
  });

  // Pins: a bare call sends no query string at all, so the endpoint
  // applies its own defaults (every status, limit 100) — passing
  // `status=` explicitly would be a 422, since there is no "all" token.
  it("GETs /api/workers/review-queue with no query when given no options", async () => {
    let capturedUrl = "";
    const client = new ApiClient({
      baseUrl: "http://test",
      fetch: mockFetch(async (input) => {
        capturedUrl = String(input);
        return jsonResponse({
          items: [
            {
              id: "r1",
              worker_id_a: "aaaaaaaa-0000-4000-8000-000000000001",
              worker_id_b: "bbbbbbbb-0000-4000-8000-000000000002",
              match_score: 0.91,
              match_quality: "probable",
              detection_method: "batch_deduplication",
              score_breakdown: { name_score: 0.94 },
              status: "pending",
              reviewed_by: null,
              created_at: "2026-08-04T09:00:00Z",
              reviewed_at: null,
            },
          ],
          total: 1,
        });
      }),
    });
    const repo = new WorkerRepository(client);
    const items = await repo.listReviewQueue();
    expect(capturedUrl).toContain("/api/workers/review-queue");
    expect(new URL(capturedUrl).search).toBe("");
    // The list object's `items` array is unwrapped for the caller.
    expect(items).toHaveLength(1);
    expect(items[0]?.status).toBe("pending");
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
    const repo = new WorkerRepository(client);
    await repo.listReviewQueue({ status: "pending", limit: 25 });
    const url = new URL(capturedUrl);
    expect(url.pathname).toContain("/api/workers/review-queue");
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
    const repo = new WorkerRepository(client);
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
        return jsonResponse({
          id: "r1",
          worker_id_a: "aaaaaaaa-0000-4000-8000-000000000001",
          worker_id_b: "bbbbbbbb-0000-4000-8000-000000000002",
          match_score: 0.91,
          match_quality: "probable",
          detection_method: "batch_deduplication",
          score_breakdown: { name_score: 0.94 },
          status: "confirmed",
          reviewed_by: null,
          created_at: "2026-08-04T09:00:00Z",
          reviewed_at: "2026-08-04T09:05:00Z",
        });
      }),
    });
    const repo = new WorkerRepository(client);
    const decided = await repo.decideReview("r1", "confirmed");
    expect(capturedMethod).toBe("POST");
    expect(capturedUrl).toContain("/api/workers/review-queue/r1/decision");
    expect(JSON.parse(capturedBody)).toEqual({ status: "confirmed" });
    expect(decided.status).toBe("confirmed");
  });
});

// The service answers `{ matches, total }` (`MatchResultsResponse` in
// src/api/rest/handlers.rs), never a bare array. Typed as an array, the
// match page read `.length` of an object and never showed a match.
describe("WorkerRepository.match", () => {
  const candidate = {
    worker: { id: "w1", name: { family: "Smith", given: ["Ann"] } },
    score: 0.91,
    quality: "probable",
  };

  it("unwraps the service's { matches, total }", async () => {
    const repo = new WorkerRepository(
      new ApiClient({
        baseUrl: "http://x",
        fetch: mockFetch(async (input, init) => {
          expect(String(input)).toBe("http://x/api/workers/match");
          expect(init?.method).toBe("POST");
          return jsonResponse({ matches: [candidate], total: 1 });
        }),
      }),
    );
    expect(await repo.match({ name: { family: "Smith" } })).toEqual([candidate]);
  });
});
