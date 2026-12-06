import type { Handle } from "@sveltejs/kit/hooks";

// BFF entry point: read the httpOnly session cookie on every request
// and expose the opaque session id to server endpoints via `locals`.
// The browser never reads the cookie; only the SvelteKit server does,
// and only the server talks to the services (PF-T18, per
// `agents/share/authentication-sessions.md`).
import { SESSION_COOKIE } from "#lib/server/session.js";
import { withSecurityHeaders } from "#lib/security-headers.js";

export const handle: Handle = async ({ event, resolve }) => {
  event.locals.sessionId = event.cookies.get(SESSION_COOKIE) ?? null;
  return withSecurityHeaders(await resolve(event));
};
