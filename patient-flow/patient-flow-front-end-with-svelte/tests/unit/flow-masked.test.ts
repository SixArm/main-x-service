// Corridor-mode whiteboard masking (DEPLOY-1): getWhiteboard and
// pollWhiteboard pass `?masked=1` to the BFF proxy whenever `masked = true`
// so initial loads and ETag polls receive server-redacted payloads.

import { describe, expect, it, vi } from "vitest";
import { getWhiteboard, pollWhiteboard } from "#lib/api/flow.js";

describe("whiteboard masked query propagation", () => {
  it("appends ?masked=1 when masked=true and omits it when masked=false", async () => {
    const mockFetch = vi.fn().mockImplementation(async () =>
      new Response(JSON.stringify({ ward_pid: "w1", cards: [] }), {
        status: 200,
        headers: { "content-type": "application/json", etag: 'W/"1"' },
      }),
    );

    await getWhiteboard("ward-1", mockFetch as unknown as typeof fetch, false);
    expect(mockFetch.mock.calls[0][0]).toBe("/api/proxy/api/whiteboard/ward-1");

    await getWhiteboard("ward-1", mockFetch as unknown as typeof fetch, true);
    expect(mockFetch.mock.calls[1][0]).toBe(
      "/api/proxy/api/whiteboard/ward-1?masked=1",
    );

    const origFetch = globalThis.fetch;
    globalThis.fetch = mockFetch as unknown as typeof fetch;
    try {
      await pollWhiteboard("ward-1", 'W/"1"', false);
      expect(mockFetch.mock.calls[2][0]).toBe("/api/proxy/api/whiteboard/ward-1");

      await pollWhiteboard("ward-1", 'W/"1"', true);
      expect(mockFetch.mock.calls[3][0]).toBe(
        "/api/proxy/api/whiteboard/ward-1?masked=1",
      );
    } finally {
      globalThis.fetch = origFetch;
    }
  });
});
