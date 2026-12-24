// Sign-out must work when the authentication service does not: the local
// cookies go and the browser is sent on, whatever happens upstream. The
// failed revocation is logged, without the credential it carried.
import { afterEach, describe, expect, it, vi } from "vitest";
import { actions } from "../../src/routes/+page.server";

type Handler = (event: unknown) => unknown;
const signout = actions.signout! as unknown as Handler;

/** Sign out with `fetch` as the way to the authentication service. */
async function signOut(fetch: () => Promise<Response>) {
  const cookies = new Map([
    ["__Host-mxi_session", "sid-secret"],
    ["__Host-mxi_csrf", "csrf-secret"],
  ]);
  const log = vi.spyOn(console, "error").mockImplementation(() => {});
  let outcome: unknown;
  try {
    await signout({
      locals: { sessionId: "sid-secret", csrfToken: "csrf-secret" },
      cookies: {
        get: (name: string) => cookies.get(name),
        delete: (name: string) => void cookies.delete(name),
      },
      fetch,
    });
  } catch (thrown) {
    outcome = thrown;
  }
  return { cookies, log: log.mock.calls, outcome };
}

describe("sign-out when the authentication service fails", () => {
  afterEach(() => void vi.restoreAllMocks());

  it("clears the cookies and redirects when it is unreachable", async () => {
    const { cookies, log, outcome } = await signOut(async () => {
      throw new TypeError("fetch failed: cookie __Host-mxi_session=sid-secret");
    });
    expect(outcome).toMatchObject({ status: 303, location: "/signin" });
    expect(cookies.size).toBe(0);
    expect(log).toHaveLength(1);
    expect(log.flat().join(" ")).toContain("TypeError");
    expect(log.flat().join(" ")).not.toContain("secret");
  });

  it("does the same when the revocation itself fails", async () => {
    let calls = 0;
    const { cookies, log, outcome } = await signOut(async () => {
      calls += 1;
      if (calls === 1) return Response.json({ token: "v4.public.secret" });
      throw new TypeError("bad header: Bearer v4.public.secret");
    });
    expect(calls).toBe(2);
    expect(outcome).toMatchObject({ status: 303, location: "/signin" });
    expect(cookies.size).toBe(0);
    expect(log.flat().join(" ")).not.toContain("secret");
  });
});
