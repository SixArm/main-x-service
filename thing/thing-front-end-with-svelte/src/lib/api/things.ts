import { ApiClient, nextLink } from "./client.js";
import type {
  AuditEntry,
  BatchDeduplicationRequest,
  BatchDeduplicationResponse,
  MatchRequest,
  MatchResult,
  MergeRequest,
  MergeResponse,
  ReviewDecision,
  ReviewQueueItem,
  ReviewQueueListResponse,
  ReviewStatus,
  Thing,
} from "./types.js";
import { API_BASE_URL } from "#lib/config.js";

/**
 * Query parameters for `GET /api/things/review-queue`.
 *
 * `status` filters to one stored disposition; omitting it (rather than
 * sending a literal `"all"`, which the service does not recognise and
 * answers `422 INVALID_STATUS` for) returns every status. `limit` caps
 * the page size (service default 100, hard cap 500) — there is no
 * `offset`; the endpoint offers no paging beyond the cap.
 */
export interface ReviewQueueOptions {
  status?: ReviewStatus;
  limit?: number;
}

/** One page of the review queue, and where the next one is. */
export interface ReviewQueuePage {
  /** The items on this page, newest first. */
  items: ReviewQueueItem[];
  /** Pass to {@link ThingRepository.nextReviewQueuePage} for the page
   *  after this; `null` on the last page. */
  next: string | null;
}

/**
 * Parameters for {@link ThingRepository.list}.
 *
 * `limit` sizes a first page and `mask_sensitive` requests server-side
 * masking of sensitive fields, same as {@link SearchOptions}. `next` is
 * a previous page's {@link Page.next}: when given, it is fetched as is,
 * since the service signed it for exactly the query that produced it,
 * and the other options are ignored.
 */
export interface ListOptions {
  limit?: number;
  mask_sensitive?: boolean;
  next?: string;
}

/**
 * Parameters for a Thing search query.
 *
 * `q` is the search text; `fuzzy` enables edit-distance tolerance and
 * `phonetic` enables Soundex matching. `limit` caps the one page the
 * service returns (default 10, at most 100), and `mask_sensitive`
 * requests server-side masking of sensitive fields.
 */
export interface SearchOptions {
  q: string;
  limit?: number;
  fuzzy?: boolean;
  phonetic?: boolean;
  mask_sensitive?: boolean;
}

/**
 * One page of things, and where the next one is. There is no total: the
 * service sends none, because a count would describe rows the caller's
 * policy may hide.
 */
export interface Page {
  /** The things on this page. */
  items: Thing[];
  /** The next page's URL, from `Link: rel="next"`, to pass back as
   *  {@link ListOptions.next}; `null` on the last page. */
  next: string | null;
}

/**
 * High-level, resource-bound client for the Thing Service REST API.
 *
 * Wraps an {@link ApiClient} and exposes one method per endpoint with
 * concrete request/response types, so pages never hand-build URLs. Stateless
 * beyond its injected client, so constructing one per page/component (the
 * project's "no global HTTP stores" rule) is intentional and cheap.
 */
// Resource-bound REST client for Thing Service. One instance per page
// is fine; the client is stateless aside from base URL + headers.
export class ThingRepository {
  /** @param http - The lower-level HTTP client to delegate to. */
  constructor(private readonly http: ApiClient) {}

  /**
   * Convenience factory building a repository against the configured
   * {@link API_BASE_URL}.
   *
   * @param fetchFn - Optional `fetch` to inject (pass `event.fetch` from a
   *   SvelteKit load function; omit in the browser to use the global).
   * @returns A ready-to-use {@link ThingRepository}.
   */
  static withFetch(fetchFn?: typeof fetch): ThingRepository {
    return new ThingRepository(
      new ApiClient({ baseUrl: API_BASE_URL, fetch: fetchFn }),
    );
  }

  /**
   * Full-text search for Things, normalising the response shape.
   *
   * WHY the normalisation: the service may return either a bare array or
   * a `{ results }` object depending on version/endpoint; this method
   * collapses both into a stable {@link Page} so callers never branch.
   * Search answers one top-N page, so `next` is `null` unless the
   * service starts sending `Link: rel="next"` here too.
   *
   * @param opts - Query text and search flags.
   * @returns Matching things, and the next page's URL or `null`.
   * @throws {ApiError} On a failed request.
   */
  async search(opts: SearchOptions): Promise<Page> {
    const { data, response } = await this.http.getWithHeaders<
      Thing[] | { results: Thing[] }
    >("/api/things/search", {
      query: {
        q: opts.q,
        limit: opts.limit,
        fuzzy: opts.fuzzy,
        phonetic: opts.phonetic,
        mask_sensitive: opts.mask_sensitive,
      },
    });
    // The service's `SearchResponse` names the array field `results`
    // (src/api/rest/handlers.rs), not `items` — confirmed against the
    // Rust source after a live walkthrough against a real thing-service
    // found this client crashing `/things` on every real search (empty
    // or not): `data.items` was always `undefined`, so `.map` on it in
    // `ThingGrid` threw. Every stub in this crate's own tests encoded
    // the same wrong field name, so nothing here ever caught it.
    const items = Array.isArray(data) ? data : data.results;
    return { items, next: nextLink(response.headers.get("link")) };
  }

  /**
   * Enumerate the Things collection directly (T-15) — distinct from
   * {@link search}: `/things/search` has no way to mean "everything".
   * A bare `q="*"` tokenises to nothing server-side and returns zero
   * hits regardless of how many records exist, so a page that wants an
   * unfiltered list (e.g. on first load, before the visitor has typed
   * anything) must call this endpoint, not fake a wildcard search.
   *
   * The service pages by signed cursor (`agents/share/restful.md`):
   * while more rows follow it sends `Link: <…>; rel="next"`, whose URL
   * this returns as `next`. Pass it back as {@link ListOptions.next} for
   * the page after.
   *
   * @param opts - A first page's size + masking flag, or a `next` URL.
   * @returns The page of things, and the next page's URL or `null`.
   * @throws {ApiError} On a failed request (`422` for a bad limit or
   *   cursor).
   */
  async list(opts: ListOptions = {}): Promise<Page> {
    const { data, response } = await this.http.getWithHeaders<
      Thing[] | { results: Thing[] }
    >(
      opts.next ?? "/api/things",
      opts.next
        ? {}
        : {
            query: {
              limit: opts.limit,
              mask_sensitive: opts.mask_sensitive,
            },
          },
    );
    const items = Array.isArray(data) ? data : data.results;
    return { items, next: nextLink(response.headers.get("link")) };
  }

  /**
   * Fetch a single Thing by id.
   * @throws {ApiError} `isNotFound` when no such Thing exists.
   */
  get(id: string): Promise<Thing> {
    return this.http.get<Thing>(`/api/things/${id}`);
  }

  /**
   * Create a new Thing.
   * @returns The persisted Thing (with server-assigned `id`).
   * @throws {ApiError} `isConflict` (409) when duplicates are detected —
   *   `details` carries the candidate {@link MatchResult}s; `isValidation`
   *   (422) on invalid input.
   */
  create(thing: Thing): Promise<Thing> {
    return this.http.post<Thing>("/api/things", { body: thing });
  }

  /**
   * Replace an existing Thing by id (full update).
   * @throws {ApiError} `isNotFound`/`isValidation` as applicable.
   */
  update(id: string, thing: Thing): Promise<Thing> {
    return this.http.put<Thing>(`/api/things/${id}`, { body: thing });
  }

  /**
   * Soft-delete a Thing (marks inactive, preserving the record + audit).
   * @throws {ApiError} `isNotFound` when no such Thing exists.
   */
  softDelete(id: string): Promise<void> {
    return this.http.delete<void>(`/api/things/${id}`);
  }

  /**
   * Run an ad-hoc match against the index for a candidate description.
   * @returns Scored candidates ordered by the service (best first).
   */
  match(request: MatchRequest): Promise<MatchResult[]> {
    return this.http.post<MatchResult[]>("/api/things/match", {
      body: request,
    });
  }

  /**
   * Check whether a candidate Thing would duplicate existing records,
   * without creating it. Accepts a partial Thing.
   */
  checkDuplicates(candidate: Partial<Thing>): Promise<MatchResult[]> {
    return this.http.post<MatchResult[]>("/api/things/check-duplicates", {
      body: candidate,
    });
  }

  /**
   * Merge a duplicate Thing into a surviving main Thing.
   * @returns The merge record plus the post-merge main Thing.
   */
  merge(request: MergeRequest): Promise<MergeResponse> {
    return this.http.post<MergeResponse>("/api/things/merge", {
      body: request,
    });
  }

  /**
   * Run a full-index deduplication scan.
   * @param request - Optional thresholds; defaults to server defaults.
   */
  deduplicate(
    request: BatchDeduplicationRequest = {},
  ): Promise<BatchDeduplicationResponse> {
    return this.http.post<BatchDeduplicationResponse>(
      "/api/things/deduplicate",
      { body: request },
    );
  }

  /**
   * Load one page of the stored review queue (newest first).
   *
   * @param options - Optional status filter + page size (see
   *   {@link ReviewQueueOptions}).
   */
  async listReviewQueuePage(
    options: ReviewQueueOptions = {},
  ): Promise<ReviewQueuePage> {
    const { data, response } =
      await this.http.getWithHeaders<ReviewQueueListResponse>(
        "/api/things/review-queue",
        { query: { status: options.status, limit: options.limit } },
      );
    return { items: data.items, next: nextLink(response.headers.get("link")) };
  }

  /** Load the page after one, by its opaque `next`. */
  async nextReviewQueuePage(from: string): Promise<ReviewQueuePage> {
    const { data, response } =
      await this.http.getWithHeaders<ReviewQueueListResponse>(from);
    return { items: data.items, next: nextLink(response.headers.get("link")) };
  }

  /** The first page of the review queue, without the way to the next. */
  async listReviewQueue(
    options: ReviewQueueOptions = {},
  ): Promise<ReviewQueueItem[]> {
    return (await this.listReviewQueuePage(options)).items;
  }

  /**
   * Decide a pending review item. Only `pending` items can be decided;
   * the service returns 422 for anything else (first writer wins).
   */
  decideReview(id: string, status: ReviewDecision): Promise<ReviewQueueItem> {
    return this.http.post<ReviewQueueItem>(
      `/api/things/review-queue/${id}/decision`,
      { body: { status } },
    );
  }

  /** Fetch a Thing with sensitive fields masked (privacy view). */
  masked(id: string): Promise<Thing> {
    return this.http.get<Thing>(`/api/things/${id}/masked`);
  }

  /**
   * Export all data held for a Thing for a GDPR subject-access request.
   * @returns An opaque export payload (shape is endpoint-defined).
   */
  exportGdpr(id: string): Promise<unknown> {
    return this.http.get<unknown>(`/api/things/${id}/export`);
  }

  /**
   * Fetch the audit history for a single Thing.
   * @param limit - Max entries to return (default 50).
   */
  audit(id: string, limit = 50): Promise<AuditEntry[]> {
    return this.http.get<AuditEntry[]>(`/api/things/${id}/audit`, {
      query: { limit },
    });
  }

  /**
   * Fetch the most recent system-wide audit entries (dashboard feed).
   * @param limit - Max entries to return (default 50).
   */
  recentAudit(limit = 50): Promise<AuditEntry[]> {
    return this.http.get<AuditEntry[]>("/api/audit/recent", {
      query: { limit },
    });
  }

  /** Liveness/health probe; resolves to the service's status string. */
  health(): Promise<{ status: string }> {
    return this.http.get<{ status: string }>("/api/health");
  }
}
