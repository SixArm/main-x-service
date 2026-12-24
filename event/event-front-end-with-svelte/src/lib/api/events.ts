import { ApiClient } from "./client.js";
import type {
  AuditEntry,
  Event,
  MatchRequest,
  MatchResult,
  MergeRequest,
  MergeResponse,
} from "./types.js";
import { API_BASE_URL } from "#lib/config.js";

/**
 * Parameters for {@link EventRepository.search}. `q` is the free-text
 * query; the rest narrow results (pagination, fuzzy matching, date window,
 * status/type facets) and `mask_sensitive` redacts protected fields.
 */
export interface SearchOptions {
  q: string;
  limit?: number;
  fuzzy?: boolean;
  mask_sensitive?: boolean;
  date_from?: string;
  date_to?: string;
  event_status?: string;
  event_type?: string;
}

/** One page of events from {@link EventRepository.search} or `nextPage`. */
export interface EventPage {
  items: Event[];
  total: number;
  /** The next page's path, or `null` on the last page. */
  next: string | null;
}

type SearchPayload = Event[] | { events: Event[]; total?: number };

/** The service may answer a bare array or an `{ events, total }` object. */
function toPage(data: SearchPayload, next: string | null): EventPage {
  if (Array.isArray(data)) return { items: data, total: data.length, next };
  return { items: data.events, total: data.total ?? data.events.length, next };
}

/**
 * Typed REST client for the Event Service, one method per endpoint. All
 * paths are mounted under `/api/` (see the service's restful.md).
 * Construct one per page/component — there is no global HTTP store.
 */
// REST client for Event Service. Endpoints are mounted under
// `/api/` — see event-service-with-axum/agents/restful.md.
export class EventRepository {
  /** @param http - The underlying {@link ApiClient} used for all calls. */
  constructor(private readonly http: ApiClient) {}

  /**
   * Convenience factory that builds a repository against the configured
   * {@link API_BASE_URL}.
   * @param fetchFn - Optional fetch override (pass `event.fetch` under SSR).
   */
  static withFetch(fetchFn?: typeof fetch): EventRepository {
    return new EventRepository(
      new ApiClient({ baseUrl: API_BASE_URL, fetch: fetchFn }),
    );
  }

  /**
   * Full-text search for events.
   *
   * Normalizes the two response shapes the service may return (a bare
   * array, or an `{ events, total }` object) into a consistent
   * `{ items, total }` result. `events` is the real service's field
   * name (event-service-with-axum/src/api/rest/handlers.rs::SearchResponse)
   * — this used to say `items`, a name the service never actually
   * sends, found only by running this client against a real
   * event-service (mirrors the identical bug found and fixed in
   * thing-front-end T-30, place-front-end T-28, and worker-front-end;
   * see any of their spec §13 for the full account).
   *
   * @param opts - Query and filter parameters.
   * @returns The matching events, this page's count and the next page's path.
   * @throws {ApiError} On a non-success response.
   */
  async search(opts: SearchOptions): Promise<EventPage> {
    const { data, next } = await this.http.getWithLink<SearchPayload>(
      "/api/events/search",
      {
        query: {
          q: opts.q,
          limit: opts.limit,
          fuzzy: opts.fuzzy,
          mask_sensitive: opts.mask_sensitive,
          date_from: opts.date_from,
          date_to: opts.date_to,
          event_status: opts.event_status,
          event_type: opts.event_type,
        },
      },
    );
    return toPage(data, next);
  }

  /** Fetch the page a previous {@link search} named in `next`. */
  async nextPage(next: string): Promise<EventPage> {
    const page = await this.http.getWithLink<SearchPayload>(next);
    return toPage(page.data, page.next);
  }

  /** Fetch a single event by id. @throws {ApiError} 404 when absent. */
  get(id: string): Promise<Event> {
    return this.http.get<Event>(`/api/events/${id}`);
  }
  /** Create a new event. @throws {ApiError} 409 on duplicate, 422 on validation error. */
  create(event: Event): Promise<Event> {
    return this.http.post<Event>("/api/events", { body: event });
  }
  /** Replace an existing event by id. @throws {ApiError} 422 on validation error. */
  update(id: string, event: Event): Promise<Event> {
    return this.http.put<Event>(`/api/events/${id}`, { body: event });
  }
  /** Soft-delete (deactivate) an event by id. */
  softDelete(id: string): Promise<void> {
    return this.http.delete<void>(`/api/events/${id}`);
  }
  /**
   * Score existing events against the given attributes; returns ranked
   * candidates.
   *
   * The service wraps candidates as `{ matches, total }`, never a bare
   * array, but a bare array is accepted too, in case a future response
   * drops the wrapper.
   */
  async match(request: MatchRequest): Promise<MatchResult[]> {
    type MatchEnvelope =
      MatchResult[] | { matches: MatchResult[]; total?: number };
    const data = await this.http.post<MatchEnvelope>("/api/events/match", {
      body: request,
    });
    return Array.isArray(data) ? data : data.matches;
  }
  /** Pre-create duplicate check: score a candidate event without persisting it. */
  checkDuplicates(candidate: Partial<Event>): Promise<MatchResult[]> {
    return this.http.post<MatchResult[]>("/api/events/check-duplicates", {
      body: candidate,
    });
  }
  /** Merge a duplicate event into a surviving one; returns the merge record + survivor. */
  merge(request: MergeRequest): Promise<MergeResponse> {
    return this.http.post<MergeResponse>("/api/events/merge", {
      body: request,
    });
  }
  /** Fetch an event with sensitive fields redacted (privacy-masked view). */
  masked(id: string): Promise<Event> {
    return this.http.get<Event>(`/api/events/${id}/masked`);
  }
  /** GDPR data export for one event; shape is service-defined, hence `unknown`. */
  exportGdpr(id: string): Promise<unknown> {
    return this.http.get<unknown>(`/api/events/${id}/export`);
  }
  /** Fetch the audit trail for one event (most recent first), capped at `limit`. */
  audit(id: string, limit = 50): Promise<AuditEntry[]> {
    return this.http.get<AuditEntry[]>(`/api/events/${id}/audit`, {
      query: { limit },
    });
  }
  /** Fetch the system-wide recent audit feed across all events, capped at `limit`. */
  recentAudit(limit = 50): Promise<AuditEntry[]> {
    return this.http.get<AuditEntry[]>("/api/audit/recent", {
      query: { limit },
    });
  }
  /** Liveness/health probe for the service. */
  health(): Promise<{ status: string }> {
    return this.http.get<{ status: string }>("/api/health");
  }
}
