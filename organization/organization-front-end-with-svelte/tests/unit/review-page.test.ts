// The review queue is paged by the service's signed cursor, whose URL carries
// the status and page size it was made for. An answer that arrives after the
// filter has changed again once replaced the newer list, and brought Load
// more back for the wrong filter.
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

const link = (cursor: string) => ({
  headers: {
    link: `</api/organizations/review-queue?limit=100&cursor=${cursor}>; rel="next"`,
  },
});
const queue = (ids: string[], cursor?: string) =>
  Response.json(
    { items: ids.map((id) => item(id)), total: ids.length },
    cursor ? link(cursor) : {},
  );

/** Answers each request with `reply`, which may hold one back. */
function stubQueue(reply: (url: string) => Response | Promise<Response>) {
  vi.stubGlobal("fetch", async (input: unknown) => reply(String(input)));
}

/** An answer to give later. */
function held() {
  let release!: (response: Response) => void;
  const response = new Promise<Response>((resolve) => (release = resolve));
  return { response, release };
}

/** Let a released answer reach the page. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

function open() {
  const view = render(Page);
  return {
    ...view,
    rows: () =>
      [...view.container.querySelectorAll(".queue tbody tr code")].map((c) =>
        c.textContent?.slice(0, 2),
      ),
    more: () => view.queryByRole("button", { name: "Load more" }),
    filter: (value: string) =>
      fireEvent.change(view.container.querySelector("#review-status")!, {
        target: { value },
      }),
  };
}

describe("organization review queue paging", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("loads the next page on request, once per row", async () => {
    // The second page repeats a row, as it does when a pair is queued
    // between the two fetches.
    stubQueue((url) =>
      url.includes("cursor=c1")
        ? queue(["r2", "r3"])
        : queue(["r1", "r2"], "c1"),
    );
    const { findByRole, rows, more } = open();
    await fireEvent.click(await findByRole("button", { name: "Load more" }));
    await waitFor(() => expect(rows()).toEqual(["r1", "r2", "r3"]));
    expect(more()).toBeNull();
  });

  it("drops a page of the old filter that lands after the new list", async () => {
    const old = held();
    stubQueue((url) => {
      if (url.includes("cursor=c1")) return old.response;
      return url.includes("status=rejected")
        ? queue(["r9"])
        : queue(["r1"], "c1");
    });
    const { findByRole, rows, more, filter } = open();
    await fireEvent.click(await findByRole("button", { name: "Load more" }));
    await filter("rejected");
    await waitFor(() => expect(rows()).toEqual(["r9"]));

    old.release(queue(["r2"], "c2"));
    await settle();
    expect(rows()).toEqual(["r9"]);
    expect(more()).toBeNull();
  });

  it("keeps the newer filter's list when the older answer lands last", async () => {
    const slow = held();
    stubQueue((url) => {
      if (url.includes("status=pending")) return slow.response;
      return url.includes("status=rejected") ? queue(["r9"]) : queue(["r1"]);
    });
    const { rows, more, filter } = open();
    await waitFor(() => expect(rows()).toEqual(["r1"]));
    await filter("pending");
    await filter("rejected");
    await waitFor(() => expect(rows()).toEqual(["r9"]));

    slow.release(queue(["r2"], "c2"));
    await settle();
    expect(rows()).toEqual(["r9"]);
    expect(more()).toBeNull();
  });

  it("does not offer the old filter's next page while the new list loads", async () => {
    const slow = held();
    stubQueue((url) =>
      url.includes("status=rejected") ? slow.response : queue(["r1"], "c1"),
    );
    const { findByRole, rows, more, filter } = open();
    await findByRole("button", { name: "Load more" });
    await filter("rejected");
    await settle();
    expect(more()).toBeNull();

    slow.release(queue(["r9"], "c9"));
    await waitFor(() => expect(rows()).toEqual(["r9"]));
    expect(more()).not.toBeNull();
  });
});
