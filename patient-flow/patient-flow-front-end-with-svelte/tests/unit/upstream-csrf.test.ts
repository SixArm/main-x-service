// The authentication service's POST /api/auth/token is cookie-authenticated:
// it answers 403 unless the session's own CSRF token is echoed in
// X-CSRF-Token (agents/share/authentication-sessions.md §4). The BFF must
// keep that token from sign-in and send it on every exchange (AUD-M1).

import { describe, it, expect } from "vitest";
import { load } from "../../src/routes/verify/+page.server";
import { GET } from "../../src/routes/api/proxy/[...path]/+server";
import { POST as signoutPost } from "../../src/routes/signout/+server";

type Handler = (event: unknown) => unknown;

/** An authentication service that, like the real one, refuses a token
 *  exchange without the session's CSRF token. */
function upstream() {
  const seen: { url: string; headers: Headers }[] = [];
  const fetch = async (input: string | URL, init: RequestInit = {}) => {
    const url = String(input);
    const headers = new Headers(init.headers);
    seen.push({ url, headers });
    if (url.includes("/api/auth/magic-link/")) {
      return new Response("{}", {
        headers: [
          ["set-cookie", "__Host-mxi_session=sid-1; HttpOnly; Path=/"],
          ["set-cookie", "__Host-mxi_csrf=session-csrf; Secure; Path=/"],
        ],
      });
    }
    if (url.endsWith("/api/auth/token")) {
      return headers.get("x-csrf-token") === "session-csrf"
        ? Response.json({ token: "v4.public.token" })
        : new Response("{}", { status: 403 });
    }
    return Response.json({});
  };
  return { seen, fetch };
}

function jar() {
  const values = new Map<string, string>();
  return {
    values,
    get: (name: string) => values.get(name),
    set: (name: string, value: string) => void values.set(name, value),
    delete: (name: string) => void values.delete(name),
  };
}

async function signedIn() {
  const service = upstream();
  const cookies = jar();
  const url = new URL("http://app.test/verify?token=t");
  await expect(
    (async () =>
      (load as unknown as Handler)({ url, fetch: service.fetch, cookies }))(),
  ).rejects.toMatchObject({ status: 303 });
  service.seen.length = 0;
  return { service, cookies, locals: { sessionId: "sid-1" } };
}

describe("the session's CSRF token (AUD-M1)", () => {
  it("lets the proxy exchange the session for a token", async () => {
    const { service, cookies, locals } = await signedIn();
    await (GET as unknown as Handler)({
      request: new Request("http://app.test/api/proxy/api/x"),
      params: { path: "api/x" },
      url: new URL("http://app.test/api/proxy/api/x"),
      locals,
      cookies,
      fetch: service.fetch,
    });
    expect(service.seen.at(-1)!.headers.get("authorization")).toBe(
      "Bearer v4.public.token",
    );
  });

  it("lets sign-out revoke the session, then forgets it", async () => {
    const { service, cookies, locals } = await signedIn();
    await expect(
      (async () =>
        (signoutPost as unknown as Handler)({
          locals,
          cookies,
          fetch: service.fetch,
        }))(),
    ).rejects.toMatchObject({ status: 303 });
    expect(service.seen.at(-1)!.url).toMatch(/\/api\/auth\/signout$/);
    expect(cookies.values.size).toBe(0);
  });
});
