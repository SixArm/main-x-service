// Pins SSO-only mode (spec/nhs-wales-supplier-assurance NWS-A3): with
// PUBLIC_MAGIC_LINK_SIGNIN_ENABLED=false the /signin action answers 404
// and does not call the authentication service. Unset keeps magic links on.
import { describe, expect, it, vi, beforeEach } from "vitest";
import { isHttpError } from "@sveltejs/kit";
import { magicLinkEnabled } from "../../src/lib/magic-link";
import { requestMagicLink } from "#lib/server/auth.js";

const mockEnv: { PUBLIC_MAGIC_LINK_SIGNIN_ENABLED?: string } = {};

vi.mock("$app/env/public", () => ({
  get PUBLIC_MAGIC_LINK_SIGNIN_ENABLED() {
    return mockEnv.PUBLIC_MAGIC_LINK_SIGNIN_ENABLED;
  },
}));

vi.mock("#lib/server/auth.js", () => ({
  requestMagicLink: vi.fn(async () => true),
}));

function formRequest(): Request {
  const body = new FormData();
  body.set("email", "a@example.com");
  return new Request("https://app.example.test/signin", {
    method: "POST",
    body,
  });
}

async function status404(run: () => unknown): Promise<void> {
  try {
    await run();
    throw new Error("expected a 404");
  } catch (err) {
    expect(isHttpError(err)).toBe(true);
    if (isHttpError(err)) expect(err.status).toBe(404);
  }
}

describe("magicLinkEnabled", () => {
  it("is on unless the value is false", () => {
    for (const on of [undefined, "", "true", "1", "yes"])
      expect(magicLinkEnabled(on)).toBe(true);
    for (const off of ["false", "FALSE", " false "])
      expect(magicLinkEnabled(off)).toBe(false);
  });
});

describe("SSO-only mode", () => {
  beforeEach(() => {
    mockEnv.PUBLIC_MAGIC_LINK_SIGNIN_ENABLED = "false";
    vi.mocked(requestMagicLink).mockClear();
  });

  it("the signin action answers 404 without calling the auth service", async () => {
    const { actions } = await import("../../src/routes/signin/+page.server");
    await status404(() =>
      actions.default({
        request: formRequest(),
        fetch,
        url: new URL("https://app.example.test/signin"),
      } as unknown as Parameters<typeof actions.default>[0]),
    );
    expect(requestMagicLink).not.toHaveBeenCalled();
  });
});

describe("default mode", () => {
  beforeEach(() => {
    delete mockEnv.PUBLIC_MAGIC_LINK_SIGNIN_ENABLED;
    vi.mocked(requestMagicLink).mockClear();
  });

  it("the signin action still sends a link", async () => {
    const { actions } = await import("../../src/routes/signin/+page.server");
    const result = await actions.default({
      request: formRequest(),
      fetch,
      url: new URL("https://app.example.test/signin"),
    } as unknown as Parameters<typeof actions.default>[0]);
    expect(result).toEqual({ sent: true, error: null });
    expect(requestMagicLink).toHaveBeenCalledTimes(1);
  });
});
