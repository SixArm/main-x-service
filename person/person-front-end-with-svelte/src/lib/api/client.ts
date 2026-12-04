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

/** Construction options for {@link ApiClient}. */
export interface ClientOptions {
  /** Base URL of the API; a trailing slash is stripped on construction. */
  baseUrl: string;
  /**
   * `fetch` implementation to use. Inject `event.fetch` from a SvelteKit
   * load function (for SSR + cookie forwarding) or a stub in tests.
   * Defaults to the global `fetch`.
   */
  fetch?: typeof fetch;
  /** Extra default headers merged into every request. */
  headers?: Record<string, string>;
}

/** Per-request options for an {@link ApiClient} call. */
export interface RequestOptions {
  /**
   * Query-string parameters. `undefined`/`null` values are skipped, so
   * optional params can be passed through without manual filtering.
   */
  query?: Record<string, string | number | boolean | undefined | null>;
  /**
   * Request body. JSON-serialized when present, **except** a `FormData`
   * body, which is passed through untouched for multipart uploads (see
   * {@link isFormDataBody}).
   */
  body?: unknown;
  /** Per-request headers, merged over the client's default headers. */
  headers?: Record<string, string>;
  /** Abort signal for cancellation (e.g. superseded search-as-you-type). */
  signal?: AbortSignal;
}

/**
 * Error thrown for any non-2xx API outcome.
 *
 * Carries the parsed RFC 9457 {@link Problem} so callers can branch on the
 * machine-readable `code` and HTTP `status` rather than parsing message
 * strings. The boolean getters cover the statuses the UI handles specially.
 */
export class ApiError extends Error {
  /** HTTP status code of the failed response. */
  readonly status: number;
  /** Machine-readable error code from the problem, or `"unknown"`. */
  readonly code: string;
  /** The problem's structured `errors` (e.g. duplicate candidates). */
  readonly details: unknown;

  /**
   * @param status HTTP status code of the response.
   * @param body Parsed problem, or `null` when the response had none.
   * @param fallbackMessage Message to use when the body carries none
   *   (e.g. a non-JSON response). Falls back further to `HTTP <status>`.
   */
  constructor(status: number, body: Problem | null, fallbackMessage?: string) {
    super(body?.detail ?? body?.title ?? fallbackMessage ?? `HTTP ${status}`);
    this.name = "ApiError";
    this.status = status;
    this.code = body?.code ?? "unknown";
    this.details = body?.errors;
  }

  /** True for `404 Not Found` (record missing / soft-deleted). */
  get isNotFound(): boolean {
    return this.status === 404;
  }
  /** True for `409 Conflict` (duplicate detected on create). */
  get isConflict(): boolean {
    return this.status === 409;
  }
  /** True for `422 Unprocessable Entity` (server-side validation failure). */
  get isValidation(): boolean {
    return this.status === 422;
  }
}

/**
 * Whether a request body is `FormData` and must therefore bypass JSON
 * serialization.
 *
 * Guards on `typeof FormData` before the `instanceof`, since the global is
 * absent in some non-browser runtimes and a bare `instanceof` would throw
 * there rather than answering "no".
 *
 * @param body - The caller-supplied request body.
 * @returns `true` when the body is a `FormData` instance.
 */
export function isFormDataBody(body: unknown): body is FormData {
  return typeof FormData !== "undefined" && body instanceof FormData;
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
 * Tiny `fetch` wrapper over the Person Service: a success is the bare JSON
 * payload, and a failure is an RFC 9457 {@link Problem}.
 *
 * Stateless aside from base URL + default headers, so it is cheap to
 * construct per page/component (the project deliberately avoids global
 * HTTP stores). `fetch` is injectable to support SSR load functions
 * (pass `event.fetch`) and tests. All failures surface as {@link ApiError}.
 */
export class ApiClient {
  private readonly baseUrl: string;
  private readonly fetchFn: typeof fetch;
  private readonly defaultHeaders: Record<string, string>;

  /** @param options See {@link ClientOptions}. */
  constructor(options: ClientOptions) {
    // Strip trailing slashes so path joining in buildUrl is predictable.
    this.baseUrl = options.baseUrl.replace(/\/+$/, "");
    // Bind the global fetch to avoid "illegal invocation" in some runtimes.
    this.fetchFn = options.fetch ?? globalThis.fetch.bind(globalThis);
    this.defaultHeaders = {
      "content-type": "application/json",
      accept: "application/json",
      ...options.headers,
    };
  }

  /** Issue a GET and unwrap the response to `T`. @param path API path. */
  get<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("GET", path, opts);
  }
  /**
   * Issue a GET and return both the parsed payload and any same-origin
   * `Link: <…>; rel="next"` target for cursor pagination.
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
  /** Issue a POST and unwrap the response to `T`. @param path API path. */
  post<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("POST", path, opts);
  }
  /** Issue a PUT and unwrap the response to `T`. @param path API path. */
  put<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("PUT", path, opts);
  }
  /** Issue a DELETE; defaults to `void` since the API returns 204. */
  delete<T = void>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("DELETE", path, opts);
  }

  /**
   * Core request pipeline shared by every verb: build the URL, send the
   * request, then classify the outcome.
   *
   * @returns The parsed body as `T`.
   * @throws {ApiError} on a non-2xx status, or a body that is present but
   *   not valid JSON.
   */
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
    const multipart = isFormDataBody(opts.body);
    if (multipart) {
      // `fetch` must set `content-type` itself here, because only it knows
      // the boundary token it generated. Leaving the client's default
      // `application/json` in place would produce a body the server cannot
      // parse (`400 BAD_MULTIPART`). Strip every casing, since a
      // per-request `headers` entry may have supplied its own.
      for (const key of Object.keys(headers)) {
        if (key.toLowerCase() === "content-type") delete headers[key];
      }
    }
    const init: RequestInit = { method, headers, signal: opts.signal };
    if (opts.body !== undefined) {
      init.body = multipart
        ? (opts.body as FormData)
        : JSON.stringify(opts.body);
    }

    const response = await this.fetchFn(url, init);

    // 204 No Content (e.g. DELETE) carries no body to unwrap.
    if (response.status === 204) {
      return { data: undefined as T, response };
    }

    // Read as text first so we can give a useful error on non-JSON
    // bodies (e.g. an HTML error page from a proxy) and tolerate an
    // empty body on otherwise-successful responses.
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

    if (!response.ok) {
      throw new ApiError(response.status, asProblem(parsed));
    }
    // Success: the body is the payload (undefined if none).
    return { data: (parsed ?? undefined) as T, response };
  }

  /**
   * Join `path` onto the base URL and append non-empty query params.
   *
   * `path` is resolved as a *relative* reference (its leading slash is
   * stripped) against the base URL, which keeps its trailing slash so
   * `URL` appends rather than replaces its path — see the inline
   * comment below for why an absolute-path reference would silently
   * drop the base's own path. `undefined`/`null` query values are
   * omitted entirely.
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
