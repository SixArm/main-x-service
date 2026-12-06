// BFF verify flow (server-side; the credential never reaches the browser).
//
// The emailed magic link lands at `/verify?token=…`. The SvelteKit server
// exchanges the single-use token at the authentication service and
// re-hosts the resulting opaque session id as an httpOnly cookie on THIS
// origin, then redirects home. No access token is ever exposed to client
// JS, localStorage, or a URL fragment.

import type { PageServerLoad } from "./$types";
import { redirect } from "@sveltejs/kit";
import {
  CSRF_COOKIE,
  CSRF_COOKIE_OPTIONS,
  SESSION_COOKIE,
  SESSION_COOKIE_OPTIONS,
  generateCsrfToken,
  csrfFromResponse,
  sessionIdFromResponse,
} from "#lib/server/session.js";
import { verifyMagicLink } from "#lib/server/auth.js";

// `page.data.title` convention (see `../+layout.svelte`): mirrors this
// route's own <svelte:head><title> so SharePicker gets the right title
// without reading the DOM. The page renders only on a missing/invalid
// link (success redirects home), so the title is constant.
export const load: PageServerLoad = async ({ url, fetch, cookies }) => {
  const token = url.searchParams.get("token");
  if (!token) {
    return { error: "missingToken" as const, title: "Sign-in link" };
  }
  // A network-level failure (the authentication service unreachable,
  // timed out, DNS failure, connection reset, …) is a different failure
  // mode from a token the service actively rejected: `fetch` throws
  // rather than resolving with a non-ok `Response`. Uncaught, that
  // propagates out of `load` and SvelteKit renders its generic 500
  // error page instead of this route's own friendly UI — the same class
  // of bug place-front-end's T-26 found and fixed, ported here. Caught
  // so the visitor sees an honest "try again" message instead, distinct
  // from "this link is invalid or has expired" (which would misattribute
  // the problem to the token when the real cause is the service being
  // unreachable).
  let upstream: Response;
  try {
    upstream = await verifyMagicLink(fetch, token);
  } catch {
    return { error: "serviceUnavailable" as const };
  }
  if (!upstream.ok) {
    return { error: "invalidToken" as const, title: "Sign-in link" };
  }
  const sid = sessionIdFromResponse(upstream);
  if (!sid) {
    return { error: "noSession" as const };
  }
  cookies.set(SESSION_COOKIE, sid, SESSION_COOKIE_OPTIONS);
  // The session's own token, which the token exchange requires; a random
  // one (for the proxy's double-submit check only) if none was issued.
  cookies.set(
    CSRF_COOKIE,
    csrfFromResponse(upstream) ?? generateCsrfToken(),
    CSRF_COOKIE_OPTIONS,
  );
  redirect(303, "/");
};
