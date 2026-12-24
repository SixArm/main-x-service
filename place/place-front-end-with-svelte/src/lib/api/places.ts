import { ApiClient } from "./client.js";
import type {
  AuditEntry,
  BatchDeduplicationRequest,
  BatchDeduplicationResponse,
  MatchRequest,
  MatchResult,
  MergeRequest,
  MergeResponse,
  Place,
  ReviewDecision,
  ReviewQueueItem,
  ReviewQueueListResponse,
  ReviewStatus,
} from "./types.js";
import { API_BASE_URL } from "#lib/config.js";

/** Parameters for {@link PlaceRepository.listReviewQueue}. */
export interface ReviewQueueOptions {
  /**
   * Restrict to one disposition. Omit for every status — the endpoint has
   * no "all" token and answers `422 INVALID_STATUS` for one it does not
   * recognise, so "all" is the *absence* of this parameter, not a value.
   */
  status?: ReviewStatus;
  /**
   * Page size. Defaults to 100 server-side and is capped at 500 there.
   * Later pages come from {@link ReviewQueuePage.next}.
   */
  limit?: number;
}

/** One page of the review queue, and where the next one is. */
export interface ReviewQueuePage {
  /** The items on this page, newest first. */
  items: ReviewQueueItem[];
  /** Pass to {@link PlaceRepository.nextReviewQueuePage} for the page
   *  after this; `null` on the last page. */
  next: string | null;
}

/**
 * One page of places, and the path of the next page — the service's
 * `Link: rel="next"` — or `null` when this is the last. There is no
 * total: the service does not send one.
 */
export interface PlacePage {
  /** The places on this page. */
  items: Place[];
  /** Pass to {@link PlaceRepository.nextPage} for the page after this. */
  next: string | null;
}

/** Options for {@link PlaceRepository.search}. */
export interface SearchOptions {
  /** Full-text query string. */
  q: string;
  /** Max results per page (the service refuses more than 100). */
  limit?: number;
  /** Enable fuzzy (typo-tolerant) matching. */
  fuzzy?: boolean;
  /** Enable phonetic (Soundex) matching. */
  phonetic?: boolean;
  /** Mask sensitive fields in results. */
  mask_sensitive?: boolean;
}

// REST client for Place Service. Endpoint shape per
// place-service-with-axum/agents/restful.md. Place Service uses
// `/check-duplicates` for duplicate-check.
/**
 * Typed REST client for the Place Service, wrapping an {@link ApiClient}.
 *
 * One repository is constructed per page/component (no global HTTP store,
 * per the project's ground rules), so each can carry its own injected
 * `fetch` (e.g. `event.fetch` in SSR load functions).
 */
export class PlaceRepository {
  /** @param http - Configured low-level client used for every call. */
  constructor(private readonly http: ApiClient) {}

  /**
   * Convenience constructor that builds an {@link ApiClient} against the
   * configured {@link API_BASE_URL}.
   * @param fetchFn - Optional fetch impl (pass `event.fetch` under SSR).
   * @returns A ready-to-use repository.
   */
  static withFetch(fetchFn?: typeof fetch): PlaceRepository {
    return new PlaceRepository(
      new ApiClient({ baseUrl: API_BASE_URL, fetch: fetchFn }),
    );
  }

  /**
   * Full-text search for places — the first page.
   *
   * Normalizes the two response shapes the service may return — a bare
   * `Place[]` or a `{ results }` object — into a single shape.
   * `results` is the real service's field name
   * (place-service-with-axum/src/api/rest/handlers.rs::SearchResponse);
   * this used to say `items`, a name the service never actually sends,
   * found only by running this client against a real place-service
   * (mirrors the identical thing-front-end T-30 finding — see its
   * spec §13).
   * @param opts - Query string plus page size/matching flags.
   * @returns The matched places and the next page's path, if any.
   */
  search(opts: SearchOptions): Promise<PlacePage> {
    return this.page("/api/places/search", {
      q: opts.q,
      limit: opts.limit,
      fuzzy: opts.fuzzy,
      phonetic: opts.phonetic,
      mask_sensitive: opts.mask_sensitive,
    });
  }

  /**
   * Enumerate the Places collection directly — distinct from
   * {@link search}: `/places/search` has no way to mean "everything".
   * A bare `q="*"` tokenises to nothing server-side and returns zero
   * hits regardless of how many records exist (mirrors the identical
   * thing-front-end T-15/T-31 finding), so a page that wants an
   * unfiltered list (e.g. on first load, before the visitor has typed
   * anything) must call this endpoint, not fake a wildcard search.
   *
   * Same response-shape normalisation as {@link search}.
   * @param opts - Page size + masking flag.
   * @returns The first page of places and the next page's path, if any.
   */
  list(
    opts: { limit?: number; mask_sensitive?: boolean } = {},
  ): Promise<PlacePage> {
    return this.page("/api/places", {
      limit: opts.limit,
      mask_sensitive: opts.mask_sensitive,
    });
  }

  /**
   * The page after one {@link search} or {@link list} returned: `next`
   * already carries its query and the signed cursor, so it is sent as
   * it is.
   * @param next - A previous page's {@link PlacePage.next}.
   */
  nextPage(next: string): Promise<PlacePage> {
    return this.page(next);
  }

  /** One page from `path`, normalising both response shapes. */
  private async page(
    path: string,
    query?: Record<string, string | number | boolean | undefined>,
  ): Promise<PlacePage> {
    const { data, next } = await this.http.getPage<
      Place[] | { results: Place[] }
    >(path, query ? { query } : undefined);
    const items = Array.isArray(data) ? data : (data?.results ?? []);
    return { items, next };
  }

  /**
   * Fetch one place by id.
   * @throws {ApiError} `isNotFound` when the id is unknown.
   */
  get(id: string): Promise<Place> {
    return this.http.get<Place>(`/api/places/${id}`);
  }

  /**
   * Create a new place.
   * @throws {ApiError} `isValidation` (422) on invalid input, or
   *   `isConflict` (409) when a duplicate is detected on create.
   */
  create(place: Place): Promise<Place> {
    return this.http.post<Place>("/api/places", { body: place });
  }

  /**
   * Replace an existing place.
   * @throws {ApiError} `isValidation` (422) or `isNotFound` (404).
   */
  update(id: string, place: Place): Promise<Place> {
    return this.http.put<Place>(`/api/places/${id}`, { body: place });
  }

  /** Soft-delete a place (marks `is_deleted`; does not hard-delete). */
  softDelete(id: string): Promise<void> {
    return this.http.delete<void>(`/api/places/${id}`);
  }

  /**
   * Score a partial place against existing records.
   * @returns Every candidate the service scored, ranked by score. The
   *   endpoint has no threshold; a caller that wants one filters.
   */
  match(request: MatchRequest): Promise<MatchResult[]> {
    return this.http.post<MatchResult[]>("/api/places/match", {
      body: request,
    });
  }

  /**
   * Duplicate-check without persisting anything.
   *
   * NOTE: the Place Service exposes this at `/api/places/check-duplicates`
   * (hyphenated), distinct from `/match`; used pre-create to warn the
   * operator before a 409 would occur.
   * @param candidate - A partial place to check.
   * @returns Potential duplicate matches.
   */
  checkDuplicates(candidate: Partial<Place>): Promise<MatchResult[]> {
    return this.http.post<MatchResult[]>("/api/places/check-duplicates", {
      body: candidate,
    });
  }

  /** Merge a duplicate place into a surviving main place. */
  merge(request: MergeRequest): Promise<MergeResponse> {
    return this.http.post<MergeResponse>("/api/places/merge", {
      body: request,
    });
  }

  /**
   * Run a batch deduplication scan over the whole index.
   * @param request - Optional thresholds; defaults to an empty body.
   */
  deduplicate(
    request: BatchDeduplicationRequest = {},
  ): Promise<BatchDeduplicationResponse> {
    return this.http.post<BatchDeduplicationResponse>(
      "/api/places/deduplicate",
      { body: request },
    );
  }

  /**
   * Load one page of the stored review queue (newest first).
   * @param options - Optional status filter + page size; see
   *   {@link ReviewQueueOptions}.
   */
  async listReviewQueuePage(
    options: ReviewQueueOptions = {},
  ): Promise<ReviewQueuePage> {
    const { data, next } = await this.http.getPage<ReviewQueueListResponse>(
      "/api/places/review-queue",
      { query: { status: options.status, limit: options.limit } },
    );
    return { items: data.items, next };
  }

  /** Load the page after one, by its opaque `next`. */
  async nextReviewQueuePage(from: string): Promise<ReviewQueuePage> {
    const { data, next } =
      await this.http.getPage<ReviewQueueListResponse>(from);
    return { items: data.items, next };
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
      `/api/places/review-queue/${id}/decision`,
      { body: { status } },
    );
  }

  /** Fetch a place with sensitive fields masked (privacy view). */
  masked(id: string): Promise<Place> {
    return this.http.get<Place>(`/api/places/${id}/masked`);
  }

  /** GDPR data export for a single place (shape is service-defined). */
  exportGdpr(id: string): Promise<unknown> {
    return this.http.get<unknown>(`/api/places/${id}/export`);
  }

  /**
   * Audit history for one place, most recent first.
   * @param limit - Max entries to return (default 50).
   */
  audit(id: string, limit = 50): Promise<AuditEntry[]> {
    return this.http.get<AuditEntry[]>(`/api/places/${id}/audit`, {
      query: { limit },
    });
  }

  /**
   * System-wide recent audit entries across all places.
   * @param limit - Max entries to return (default 50).
   */
  recentAudit(limit = 50): Promise<AuditEntry[]> {
    return this.http.get<AuditEntry[]>("/api/audit/recent", {
      query: { limit },
    });
  }

  /** Service health probe; returns the reported status string. */
  health(): Promise<{ status: string }> {
    return this.http.get<{ status: string }>("/api/health");
  }
}
