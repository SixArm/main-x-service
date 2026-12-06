import type { Problem } from "./types.js";

/**
 * Name of the browser-readable CSRF double-submit cookie. Must match
 * `CSRF_COOKIE` in `#lib/server/session.ts` — duplicated here (rather
 * than imported) because that module is server-only and SvelteKit
 * refuses to bundle it into browser code.
 */
const CSRF_COOKIE_NAME = "__Host-mxi_csrf";

/**
 * Read `CSRF_COOKIE_NAME`'s value out of `document.cookie`, or `null`
 * when absent or not running in a browser (e.g. an SSR load function
 * that injected `event.fetch` — see {@link ClientOptions.fetch}).
 */
function readCsrfCookie(): string | null {
  if (typeof document === "undefined") return null;
  const prefix = `${CSRF_COOKIE_NAME}=`;
  for (const part of document.cookie.split(";")) {
    const trimmed = part.trim();
    if (trimmed.startsWith(prefix)) {
      return decodeURIComponent(trimmed.slice(prefix.length));
    }
  }
  return null;
}

/**
 * Extract a safe same-origin relative path for `rel="next"` from an HTTP
 * `Link` header, or `null` when absent or unsafe (scheme-relative / external).
 */
export function nextLink(header: string | null): string | null {
  if (!header) return null;
  for (const part of header.split(",")) {
    const match = /^\s*<([^>]*)>\s*;\s*rel="?next"?\s*$/i.exec(part);
    const url = match?.[1];
    if (url?.startsWith("/") && !url.startsWith("//")) return url;
  }
  return null;
}

/**
 * Construction options for {@link ApiClient}.
 *
 * @property baseUrl - Origin the client targets; trailing slashes are stripped.
 * @property fetch - Optional fetch implementation to inject (SvelteKit's
 *   `event.fetch` for SSR, or a mock in tests). Defaults to the global.
 * @property headers - Extra default headers merged onto every request.
 */
export interface ClientOptions {
  baseUrl: string;
  fetch?: typeof fetch;
  headers?: Record<string, string>;
}

/**
 * Per-call options for an {@link ApiClient} request.
 *
 * @property query - Query-string params; `undefined`/`null` values are skipped.
 * @property body - JSON-serialised into the request body when present.
 * @property headers - Per-request header overrides merged over the defaults.
 * @property signal - `AbortSignal` to cancel the request.
 */
export interface RequestOptions {
  query?: Record<string, string | number | boolean | undefined | null>;
  body?: unknown;
  headers?: Record<string, string>;
  signal?: AbortSignal;
}

/**
 * Typed error thrown for any non-2xx response. Carries the HTTP `status`,
 * the machine `code` from the RFC 9457 {@link Problem}, and the problem's
 * structured `errors` as `details` (e.g. duplicate `MatchResult[]` on a
 * 409). Callers branch on the `isNotFound` / `isConflict` /
 * `isValidation` getters.
 */
export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly details: unknown;

  /**
   * @param status - HTTP status code of the failed response.
   * @param body - Parsed problem, or `null` if none was available.
   * @param fallbackMessage - Message to use when the problem has none.
   */
  constructor(status: number, body: Problem | null, fallbackMessage?: string) {
    super(body?.detail ?? body?.title ?? fallbackMessage ?? `HTTP ${status}`);
    this.name = "ApiError";
    this.status = status;
    this.code = body?.code ?? "unknown";
    this.details = body?.errors;
  }

  /** True when the resource was not found (HTTP 404). */
  get isNotFound(): boolean {
    return this.status === 404;
  }
  /** True on a duplicate/conflict (HTTP 409); `details` holds candidate matches. */
  get isConflict(): boolean {
    return this.status === 409;
  }
  /** True when the body failed server-side validation (HTTP 422). */
  get isValidation(): boolean {
    return this.status === 422;
  }
}

/**
 * Tiny fetch wrapper over the Course Service: a success is the bare JSON
 * payload, and a failure is an RFC 9457 {@link Problem}, raised as
 * {@link ApiError}. Allows fetch injection for SSR
 * load functions (pass `event.fetch`) and tests. Stateless aside from
 * its base URL and default headers, so one instance can be shared
 * freely.
 */
export class ApiClient {
  private readonly baseUrl: string;
  private readonly fetchFn: typeof fetch;
  private readonly defaultHeaders: Record<string, string>;

  /** @param options - Base URL, optional fetch, and default headers — see {@link ClientOptions}. */
  constructor(options: ClientOptions) {
    this.baseUrl = options.baseUrl.replace(/\/+$/, "");
    this.fetchFn = options.fetch ?? globalThis.fetch.bind(globalThis);
    this.defaultHeaders = {
      "content-type": "application/json",
      accept: "application/json",
      ...options.headers,
    };
  }

  /**
   * Issue a GET and return the unwrapped payload.
   * @typeParam T - Expected payload type.
   * @throws {ApiError} On any non-success response.
   */
  get<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("GET", path, opts);
  }
  /**
   * Issue a POST (JSON body via `opts.body`) and return the payload.
   * @typeParam T - Expected payload type.
   * @throws {ApiError} On any non-success response.
   */
  post<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("POST", path, opts);
  }
  /**
   * Issue a PUT (JSON body via `opts.body`) and return the payload.
   * @typeParam T - Expected payload type.
   * @throws {ApiError} On any non-success response.
   */
  put<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("PUT", path, opts);
  }
  /**
   * Issue a DELETE; resolves to `undefined` for a 204 No Content.
   * @typeParam T - Expected payload type (defaults to `void`).
   * @throws {ApiError} On any non-success response.
   */
  delete<T = void>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("DELETE", path, opts);
  }

  /**
   * Core request pipeline shared by all verbs: builds the URL,
   * serialises the body, awaits the response, then returns the parsed
   * body or throws {@link ApiError}.
   *
   * @throws {ApiError} On a 204-less non-JSON body, or a non-2xx status.
   */
  /**
   * Issue a GET and return both the parsed payload and any same-origin
   * `Link: <…>; rel="next"` target for cursor pagination.
   * @throws {ApiError} On any non-success response.
   */
  async getWithLink<T>(
    path: string,
    opts?: RequestOptions,
  ): Promise<{ data: T; next: string | null }> {
    const { data, response } = await this.requestWithResponse<T>(
      "GET",
      path,
      opts,
    );
    return { data, next: nextLink(response.headers.get("link")) };
  }

  private async request<T>(
    method: string,
    path: string,
    opts: RequestOptions = {},
  ): Promise<T> {
    const { data } = await this.requestWithResponse<T>(method, path, opts);
    return data;
  }

  private async requestWithResponse<T>(
    method: string,
    path: string,
    opts: RequestOptions = {},
  ): Promise<{ data: T; response: Response }> {
    const url = this.buildUrl(path, opts.query);
    const headers: Record<string, string> = {
      ...this.defaultHeaders,
      ...opts.headers,
    };
    // CSRF double-submit (agents/share/authentication-sessions.md §4):
    // every mutating browser-issued request echoes the readable
    // `__Host-mxi_csrf` cookie in a header, which the BFF proxy verifies
    // against the same cookie before forwarding upstream. GET/HEAD are
    // safe methods and carry no such header. `readCsrfCookie` returns
    // `null` server-side (no `document`), so an SSR load's mutating call
    // — there are none today, but if one appears — simply omits the
    // header rather than throwing.
    if (method !== "GET" && method !== "HEAD") {
      const csrfToken = readCsrfCookie();
      if (csrfToken) headers["x-csrf-token"] = csrfToken;
    }
    const init: RequestInit = {
      method,
      headers,
      signal: opts.signal,
    };
    if (opts.body !== undefined) {
      init.body = JSON.stringify(opts.body);
    }

    const response = await this.fetchFn(url, init);

    // 204 No Content (e.g. DELETE) carries no body.
    if (response.status === 204) {
      return { data: undefined as T, response };
    }

    // Read the body as text first so we can give a useful error on
    // non-JSON responses instead of an opaque SyntaxError. Empty
    // bodies stay `null`.
    let parsed: unknown = null;
    const text = await response.text();
    if (text.length > 0) {
      try {
        parsed = JSON.parse(text) as unknown;
      } catch {
        throw new ApiError(
          response.status,
          null,
          `Non-JSON response: ${text.slice(0, 200)}`,
        );
      }
    }

    // Non-2xx → error, surfacing the problem if present.
    if (!response.ok) {
      throw new ApiError(response.status, asProblem(parsed));
    }
    // Success: the body is the payload (undefined if none).
    return { data: (parsed ?? undefined) as T, response };
  }

  /**
   * Join a request path onto the base URL and append query params.
   * Leading-slash-normalises `path`, and uses the trailing slash on
   * the base so relative paths resolve against the origin root.
   */
  private buildUrl(path: string, query?: RequestOptions["query"]): string {
    // Resolve `path` as a *relative* reference against the base (its
    // leading slash is stripped): `api/persons` against `<origin>/api/proxy/`
    // resolves to `<origin>/api/proxy/api/persons`. A still-absolute path
    // (one kept starting with `/`) would instead replace the base URL's
    // entire path per the URL spec, silently discarding `/api/proxy` —
    // the bug this fixed 2026-08-03 (tasks.md FE-2).
    const url = new URL(
      path.startsWith("/") ? path.slice(1) : path,
      `${this.baseUrl}/`,
    );
    if (query) {
      for (const [k, v] of Object.entries(query)) {
        // Skip absent params so they don't serialise as the
        // string "undefined"/"null" in the query string.
        if (v === undefined || v === null) continue;
        url.searchParams.set(k, String(v));
      }
    }
    return url.toString();
  }
}

/** `value` as a problem when it is an object, else `null`. */
function asProblem(value: unknown): Problem | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Problem)
    : null;
}
