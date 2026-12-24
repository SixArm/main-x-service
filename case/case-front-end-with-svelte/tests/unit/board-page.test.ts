// The board loads one page of cases. When the service has more, it must say
// so: a partial board otherwise reads as every case there is.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, waitFor } from "@testing-library/svelte";
import BoardPage from "../../src/routes/board/+page.svelte";

// The board itself needs a real layout engine; the notice does not.
vi.mock("@svar-ui/svelte-kanban", () => ({
  Kanban: () => {},
  Willow: () => {},
  getCardShape: () => ({}),
}));

function stubCases(link?: string) {
  vi.stubGlobal("fetch", async (input: unknown) =>
    String(input).includes("/api/cases/")
      ? Response.json({ title: "Appeal", status: "Open" })
      : Response.json(
          [{ pid: "p1", title: "Appeal" }],
          link ? { headers: { link } } : {},
        ),
  );
}

describe("/board truncation notice", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("says so when another page exists", async () => {
    stubCases('</api/cases?limit=100&cursor=c1>; rel="next"');
    const { findByTestId } = render(BoardPage);
    expect(
      (await findByTestId("board-truncation-notice")).textContent,
    ).toContain("1");
  });

  it("says nothing when this page is everything", async () => {
    stubCases();
    const { findByTestId, queryByTestId } = render(BoardPage);
    await findByTestId("case-board");
    await waitFor(() =>
      expect(queryByTestId("board-truncation-notice")).toBeNull(),
    );
  });
});
