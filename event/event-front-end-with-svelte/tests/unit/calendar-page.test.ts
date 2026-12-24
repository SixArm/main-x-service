// A calendar loads one page of a search. When the service has more, it must
// say so: a partial calendar otherwise reads as a complete one.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, waitFor } from "@testing-library/svelte";
import Page from "../../src/routes/calendar/+page.svelte";

// The calendar itself needs a real layout engine; the notice does not.
vi.mock("@svar-ui/svelte-calendar", () => ({
  Calendar: () => {},
  Willow: () => {},
}));

/** Answer the search as the service does: `total` counts this page only,
 *  and `Link: rel="next"` says whether more follow. */
function stubSearch(link?: string) {
  vi.stubGlobal("fetch", async () =>
    Response.json(
      {
        events: [
          { id: "e1", name: "Clinic", start_date: "2026-05-01T09:00:00Z" },
        ],
        total: 1,
      },
      link ? { headers: { link } } : {},
    ),
  );
}

describe("calendar truncation notice", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("says so when another page exists", async () => {
    stubSearch('</api/events/search?q=*&limit=200&cursor=c1>; rel="next"');
    const { findByTestId } = render(Page);
    expect(
      (await findByTestId("calendar-truncation-notice")).textContent,
    ).toContain("1");
  });

  it("says nothing when this page is everything", async () => {
    stubSearch();
    const { container, queryByTestId } = render(Page);
    await waitFor(() =>
      expect(container.querySelector(".calendar-wrap")).not.toBeNull(),
    );
    expect(queryByTestId("calendar-truncation-notice")).toBeNull();
  });
});
