// Lean fetch wrapper for the Care Pathway Service.
//
// The service is an axa app: handlers return RAW JSON (no
// {success,data,error} envelope), so this client returns the parsed
// body directly and throws ApiError on non-2xx.
//
// Auth is handled by the same-origin BFF proxy (it injects a server-
// exchanged PASETO), so this client attaches no bearer of its own — only
// an explicit per-request `token` override, if ever passed. See
// `agents/share/authentication-sessions.md`.

import { csrfHeader } from "#lib/csrf.js";

/** Construction options for {@link ApiClient}. */
export interface ClientOptions {
  /** Service base URL; any trailing slash is trimmed at construction. */
  baseUrl: string;
  /**
   * `fetch` implementation to use. Defaults to the global `fetch`;
   * injectable so SvelteKit's `load` fetch or a test fake can be passed.
   */
  fetch?: typeof fetch;
}

/** Per-request options for the {@link ApiClient} verb methods. */
export interface RequestOptions {
  /**
   * Request body. JSON-serialized when present, **except** a `FormData`
   * body (a multipart upload — the native bulk import's file field),
   * which is passed through untouched; see {@link isFormDataBody}.
   */
  body?: unknown;
  /**
   * Per-call bearer token override. A string forces that token; an
   * explicit `null`/`""` suppresses the `Authorization` header. The BFF
   * proxy injects the bearer server-side, so this is normally omitted.
   */
  token?: string | null;
  /** Extra request headers, merged over the JSON content/accept defaults. */
  headers?: Record<string, string>;
  /** Abort signal to cancel the request. */
  signal?: AbortSignal;
}

/**
 * Error thrown for any non-2xx HTTP response. Carries the status code and
 * the parsed (or raw) response body so callers can branch on them.
 */
export class ApiError extends Error {
  /** The HTTP status code of the failing response. */
  readonly status: number;
  /** The parsed response body (or raw text fragment when not JSON). */
  readonly body: unknown;

  /**
   * @param status - HTTP status code of the response.
   * @param message - Human-readable message (server-supplied or `HTTP <n>`).
   * @param body - Optional parsed/raw response body for inspection.
   */
  constructor(status: number, message: string, body?: unknown) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.body = body;
  }

  /** `true` when the response was `401 Unauthorized` (token missing/invalid). */
  get isUnauthorized(): boolean {
    return this.status === 401;
  }
  /** `true` when the response was `400 Bad Request`. */
  get isBadRequest(): boolean {
    return this.status === 400;
  }
  /**
   * `true` when the response was `404 Not Found` — for a bulk job, this
   * covers both an unknown id and one past its retention TTL; the
   * service deliberately does not distinguish the two.
   */
  get isNotFound(): boolean {
    return this.status === 404;
  }
}

/**
 * Whether a request body is `FormData` and must therefore bypass JSON
 * serialization (a multipart upload).
 *
 * Guards on `typeof FormData` before the `instanceof`, since the global
 * is absent in some non-browser runtimes and a bare `instanceof` would
 * throw there rather than answering "no".
 *
 * @param body - The caller-supplied request body.
 * @returns `true` when the body is a `FormData` instance.
 */
export function isFormDataBody(body: unknown): body is FormData {
  return typeof FormData !== "undefined" && body instanceof FormData;
}

/** The size of a first page to request. */
export interface PageRequest {
  /** Page size; omitted ⇒ the service default. */
  limit?: number;
}

/** One page of a collection, and where the next one is. */
export interface Page<T> {
  /** The rows in this page. */
  items: T[];
  /** The next page's URL, to pass back to `getPage`, or `null` when this
   *  is the last page. */
  next: string | null;
}

/**
 * The URL of `rel="next"` in a `Link` header, or `null` when there is
 * none. Only a same-origin path is taken, so a header cannot send the
 * client somewhere else.
 */
export function nextLink(header: string | null): string | null {
  if (!header) return null;
  for (const part of header.split(",")) {
    const match = /^\s*<([^>]*)>\s*;\s*rel="?next"?\s*$/.exec(part);
    const url = match?.[1];
    if (url?.startsWith("/") && !url.startsWith("//")) return url;
  }
  return null;
}

/**
 * Lean JSON `fetch` wrapper for the care-pathway service.
 *
 * The service returns RAW JSON (no `{success,data,error}` envelope), so
 * the verb helpers resolve the parsed body directly and throw
 * {@link ApiError} on any non-2xx response. The BFF proxy injects the
 * bearer server-side, so this client sends one only when an explicit
 * per-call `token` is passed (via `RequestOptions.token`).
 */
export class ApiClient {
  private readonly baseUrl: string;
  private readonly fetchFn: typeof fetch;

  /** @param options - Base URL and optional `fetch` implementation. */
  constructor(options: ClientOptions) {
    // Trim trailing slash so URL joining below never doubles up.
    this.baseUrl = options.baseUrl.replace(/\/+$/, "");
    // Bind the global `fetch` so it is callable detached from `globalThis`.
    this.fetchFn = options.fetch ?? globalThis.fetch.bind(globalThis);
  }

  /**
   * Issue a `GET` and resolve the parsed JSON body as `T`.
   * @param path - Path (absolute or root-relative) under the base URL.
   * @param opts - Optional per-request options.
   */
  get<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("GET", path, opts);
  }
  /**
   * Issue a `POST` (typically with `opts.body`) and resolve the parsed body.
   * @param path - Path under the base URL.
   * @param opts - Optional per-request options (usually `{ body }`).
   */
  post<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("POST", path, opts);
  }
  /**
   * Issue a `PUT` (typically with `opts.body`) and resolve the parsed body.
   * @param path - Path under the base URL.
   * @param opts - Optional per-request options (usually `{ body }`).
   */
  put<T>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("PUT", path, opts);
  }
  /**
   * Issue a `DELETE`. The service's soft-delete returns an empty body, so
   * the default `T` is `void`.
   * @param path - Path under the base URL.
   * @param opts - Optional per-request options.
   */
  delete<T = void>(path: string, opts?: RequestOptions): Promise<T> {
    return this.request<T>("DELETE", path, opts);
  }

  /**
   * `GET` and resolve the **raw response text**, unparsed — for a
   * non-JSON body such as a JSONL/CSV bulk export. Still throws
   * {@link ApiError} on a non-2xx response.
   *
   * @param path - Path under the base URL.
   * @param opts - Optional per-request options.
   */
  async getText(path: string, opts: RequestOptions = {}): Promise<string> {
    const headers: Record<string, string> = {
      accept: "application/x-ndjson, text/csv, text/plain, */*",
      ...opts.headers,
    };
    if (opts.token) headers.authorization = `Bearer ${opts.token}`;
    const url = new URL(
      path.startsWith("/") ? path.slice(1) : path,
      `${this.baseUrl}/`,
    ).toString();
    const response = await this.fetchFn(url, {
      method: "GET",
      headers,
      signal: opts.signal,
    });
    const text = await response.text();
    if (!response.ok) {
      throw new ApiError(
        response.status,
        text.slice(0, 200) || `HTTP ${response.status}`,
      );
    }
    return text;
  }

  /**
   * Core request pipeline: build headers (+ optional bearer), send the
   * request, parse the body, and throw {@link ApiError} on non-2xx.
   *
   * @param method - HTTP verb.
   * @param path - Path under the base URL.
   * @param opts - Per-request options.
   * @returns The parsed JSON body as `T` (or `undefined` for an empty body).
   * @throws {ApiError} When the response status is not 2xx.
   */
  /**
   * `GET` one page of a collection, returning the body **and** the link
   * to the next page the service sends (`agents/share/restful.md`).
   *
   * The plain {@link get} discards response headers, which is fine for a
   * single record and useless for a collection: whether more rows follow
   * is said by `Link: <…>; rel="next"`, whose URL carries a cursor the
   * service signed. There is no total.
   * @param path Collection path, e.g. `/api/care-pathways`, or a page's
   *   {@link Page.next} to fetch the page after it.
   * @param page Optional `limit`, for a first page; a `next` URL already
   *   carries its own.
   * @returns The rows plus the next page's URL, or `null` on the last.
   */
  async getPage<T>(
    path: string,
    page: PageRequest = {},
    opts: RequestOptions = {},
  ): Promise<Page<T>> {
    const query = new URLSearchParams();
    if (page.limit !== undefined) query.set("limit", String(page.limit));
    const suffix = query.toString();
    const { data, response } = await this.requestWithResponse<T[]>(
      "GET",
      suffix ? `${path}${path.includes("?") ? "&" : "?"}${suffix}` : path,
      opts,
    );
    return { items: data ?? [], next: nextLink(response.headers.get("link")) };
  }

  /**
   * `GET` a body that is not a bare array, with the link to the next page
   * the service sends: {@link getPage} for an endpoint that wraps its rows.
   */
  async getWithLink<T>(
    path: string,
    opts: RequestOptions = {},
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

  /**
   * As {@link request}, but also returns the raw {@link Response} so a
   * caller can read headers (see {@link getPage}).
   */
  private async requestWithResponse<T>(
    method: string,
    path: string,
    opts: RequestOptions = {},
  ): Promise<{ data: T; response: Response }> {
    const headers: Record<string, string> = {
      "content-type": "application/json",
      accept: "application/json",
      ...csrfHeader(method),
      ...opts.headers,
    };
    // The BFF proxy injects the bearer server-side; this client sends a
    // bearer only when one is explicitly passed for this request.
    if (opts.token) {
      headers.authorization = `Bearer ${opts.token}`;
    }

    const multipart = isFormDataBody(opts.body);
    if (multipart) {
      // `fetch` must set `content-type` itself here, because only it
      // knows the boundary token it generates. Leaving the default
      // `application/json` in place would produce a body the service
      // cannot parse (`400 bad_multipart`). Strip every casing, since a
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

    // Resolve `path` as a *relative* reference against the base (its
    // leading slash is stripped): `api/persons` against `<origin>/api/proxy/`
    // resolves to `<origin>/api/proxy/api/persons`. A still-absolute path
    // (one kept starting with `/`) would instead replace the base URL's
    // entire path per the URL spec, silently discarding `/api/proxy` —
    // the bug this fixed 2026-08-03 (tasks.md FE-2).
    const url = new URL(
      path.startsWith("/") ? path.slice(1) : path,
      `${this.baseUrl}/`,
    ).toString();
    const response = await this.fetchFn(url, init);

    // Read the body as text first so an empty body (soft-delete) and a
    // non-JSON error body are both handled without throwing on parse.
    const text = await response.text();
    let parsed: unknown = undefined;
    if (text.length > 0) {
      try {
        parsed = JSON.parse(text);
      } catch {
        // Non-JSON body: on an error response, surface a truncated
        // snippet; on success, leave `parsed` undefined.
        if (!response.ok) {
          throw new ApiError(response.status, text.slice(0, 200));
        }
      }
    }

    if (!response.ok) {
      // Prefer a server-supplied message; fall back to the status line.
      const message = extractMessage(parsed) ?? `HTTP ${response.status}`;
      throw new ApiError(response.status, message, parsed);
    }
    return { data: parsed as T, response };
  }
}

/**
 * Pull a human-readable message out of a JSON error body, checking the
 * keys `detail` / `error` / `message` / `title` in order. axa answers
 * errors as RFC 9457 problems, whose reason is `detail` and whose `title`
 * is always present.
 *
 * @param body - The parsed response body.
 * @returns The first string-valued message found, or `undefined`.
 */
function extractMessage(body: unknown): string | undefined {
  if (body && typeof body === "object") {
    const record = body as Record<string, unknown>;
    for (const key of ["detail", "error", "message", "title"]) {
      const value = record[key];
      if (typeof value === "string") return value;
    }
  }
  return undefined;
}
