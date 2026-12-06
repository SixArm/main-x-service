// BFF reverse proxy for patient-flow API calls.
//
// The browser calls this same-origin proxy; the server forwards to the
// patient-flow service. No token ever lives in browser JS: when a
// session cookie is present (PF-T18 magic-link flow), the server
// exchanges it for a short-lived PASETO and injects the bearer here.
// With `PATIENT_FLOW_REQUIRE_AUTH` off (the shipped default) the
// unauthenticated forward is sufficient and the exchange is skipped.

import type { RequestHandler } from "./$types";
import { PATIENT_FLOW_API_URL } from "#lib/server/config.js";
import { exchangeToken } from "#lib/server/auth.js";
import { CSRF_COOKIE, verifyCsrf } from "#lib/server/session.js";

/** Methods that do not change state, and so need no CSRF proof. */
const SAFE_METHODS = new Set(["GET", "HEAD"]);

function csrfRejection(): Response {
  return new Response(JSON.stringify({ error: "csrf" }), {
    status: 403,
    headers: { "content-type": "application/json" },
  });
}

/** The origin of a `Referer` value, or `null` if absent or unparseable. */
function refererOrigin(referer: string | null): string | null {
  if (!referer) return null;
  try {
    return new URL(referer).origin;
  } catch {
    return null;
  }
}

const proxy: RequestHandler = async ({
  request,
  params,
  url,
  locals,
  fetch,
  cookies,
}) => {
  if (!SAFE_METHODS.has(request.method)) {
    // CSRF (agents/share/authentication-sessions.md §4): a double-submit
    // token, then an Origin/Referer backstop that only rejects a value
    // which is present and disagrees.
    const headerToken = request.headers.get("x-csrf-token");
    if (!verifyCsrf(cookies.get(CSRF_COOKIE), headerToken)) {
      return csrfRejection();
    }
    const source =
      request.headers.get("origin") ??
      refererOrigin(request.headers.get("referer"));
    if (source && source !== url.origin) {
      return csrfRejection();
    }
  }

  const target = `${PATIENT_FLOW_API_URL}/${params.path}${url.search}`;

  // Copy request headers, but drop hop-by-hop / origin-specific ones and
  // never forward the browser's cookie to the entity service.
  const headers = new Headers(request.headers);
  headers.delete("cookie");
  headers.delete("host");
  headers.delete("connection");
  headers.delete("content-length");
  headers.set("accepts-version", "1.0");

  // Session → short-lived PASETO, server-side only (PF-T18).
  if (locals.sessionId) {
    const token = await exchangeToken(
      fetch,
      locals.sessionId,
      cookies.get(CSRF_COOKIE),
    );
    if (token) headers.set("authorization", `Bearer ${token}`);
  }

  const init: RequestInit = { method: request.method, headers };
  if (request.method !== "GET" && request.method !== "HEAD") {
    init.body = await request.arrayBuffer();
  }

  const upstream = await fetch(target, init);

  const responseHeaders = new Headers();
  for (const name of ["content-type", "etag"]) {
    const value = upstream.headers.get(name);
    if (value) responseHeaders.set(name, value);
  }
  return new Response(upstream.body, {
    status: upstream.status,
    headers: responseHeaders,
  });
};

export const GET = proxy;
export const POST = proxy;
export const PUT = proxy;
export const PATCH = proxy;
export const DELETE = proxy;
