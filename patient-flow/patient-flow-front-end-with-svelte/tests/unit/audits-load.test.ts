// The recent feed covers every ward, so the service refuses it to a
// ward-scoped caller. The page must still load, to offer the handover query.
import { describe, expect, it } from "vitest";
import { load } from "../../src/routes/audits/+page";

const problem = (status: number) =>
  Response.json({ title: "refused", status }, { status });

/** Run the loader with `/api/audits/recent` answering `recent`. */
const run = (recent: Response) =>
  load({
    fetch: async (input: RequestInfo | URL) =>
      String(input).includes("/audits/recent") ? recent : Response.json([]),
    url: new URL("http://localhost/audits"),
  } as unknown as Parameters<typeof load>[0]);

describe("the audits page", () => {
  it("loads, and says so, when the recent feed is refused", async () => {
    await expect(run(problem(403))).resolves.toMatchObject({
      entries: [],
      recentRefused: true,
    });
  });

  it("does not take another failure for a refusal", async () => {
    await expect(run(problem(503))).rejects.toMatchObject({ status: 503 });
  });
});
