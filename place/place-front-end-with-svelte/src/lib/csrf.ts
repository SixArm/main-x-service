// The browser half of the proxy's double-submit CSRF check
// (agents/share/authentication-sessions.md §4).

/** The readable (not httpOnly) cookie `/verify` sets at sign-in. */
const CSRF_COOKIE = "__Host-mxi_csrf";

/** The `X-CSRF-Token` header a request with this method has to carry:
 *  none for a safe method, outside a browser, or when signed out. */
export function csrfHeader(method: string): Record<string, string> {
  if (method === "GET" || method === "HEAD") return {};
  if (typeof document === "undefined") return {};
  const prefix = `${CSRF_COOKIE}=`;
  for (const part of document.cookie.split(";")) {
    const trimmed = part.trim();
    if (trimmed.startsWith(prefix)) {
      return {
        "x-csrf-token": decodeURIComponent(trimmed.slice(prefix.length)),
      };
    }
  }
  return {};
}
