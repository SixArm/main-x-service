// The service pages its review queue by a signed cursor and names the next
// page in `Link: rel="next"`. The page used to show the first one as if it
// were the whole queue.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import Page from "../../src/routes/review/+page.svelte";

// The board needs a real layout engine; the queue table does not.
vi.mock("@svar-ui/svelte-kanban", () => ({
  Kanban: () => {},
  Willow: () => {},
  getCardShape: () => ({}),
}));

const item = (id: string, status = "pending") => ({
  id,
  organization_id_a: `${id}-a`,
  organization_id_b: `${id}-b`,
  match_score: 0.8,
  match_quality: "probable",
  detection_method: "batch",
  provenance: "operator",
  status,
  created_at: "2026-12-01T00:00:00Z",
});

const NEXT = "/api/organizations/review-queue?limit=2&cursor=c1";

/** Two pages. The second repeats a row, as it does when a pair is queued
 *  between the two fetches. */
function stubQueue() {
  const urls: string[] = [];
  vi.stubGlobal("fetch", async (input: unknown, init?: RequestInit) => {
    const url = String(input);
    urls.push(`${init?.method ?? "GET"} ${url}`);
    if (url.endsWith("/decision"))
      return Response.json(item("r1", "confirmed"));
    if (url.includes("cursor=c1")) {
      return Response.json({ items: [item("r2"), item("r3")], total: 2 });
    }
    return Response.json(
      { items: [item("r1"), item("r2")], total: 2 },
      { headers: { link: `<${NEXT}>; rel="next"` } },
    );
  });
  return urls;
}

describe("organization review queue paging", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("loads the next page on request, once per row", async () => {
    const urls = stubQueue();
    const { container, findByRole, queryByRole } = render(Page);
    const rows = () => container.querySelectorAll(".queue tbody tr").length;
    const more = await findByRole("button", { name: "Load more" });
    expect(rows()).toBe(2);

    await fireEvent.click(more);
    await waitFor(() => expect(rows()).toBe(3));
    expect(urls.at(-1)).toContain(NEXT);
    expect(queryByRole("button", { name: "Load more" })).toBeNull();
  });
});
