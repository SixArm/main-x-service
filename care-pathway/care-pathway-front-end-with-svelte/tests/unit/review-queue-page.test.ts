// The service pages its review queue by a signed cursor and names the next
// page in `Link: rel="next"`. The page used to show the first one as if it
// were the whole queue.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import Page from "../../src/routes/review-queue/+page.svelte";

const item = (id: string, status = "pending") => ({
  id,
  pathway_id_a: `${id}-a`,
  pathway_id_b: `${id}-b`,
  match_score: 0.8,
  match_quality: "probable",
  detection_method: "batch",
  provenance: "operator",
  status,
  created_at: "2026-12-01T00:00:00Z",
});

const NEXT = "/api/care-pathways/review-queue?limit=2&cursor=c1";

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

describe("care-pathway review queue paging", () => {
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

  // Deciding a row takes it out of the filtered queue, so every later row
  // moves up one and the cursor in hand would skip one.
  it("reloads after a decision while more pages exist", async () => {
    const urls = stubQueue();
    const { findAllByRole } = render(Page);
    const [confirm] = await findAllByRole("button", {
      name: "Confirm duplicate",
    });
    await fireEvent.click(confirm!);
    await waitFor(() =>
      expect(urls.at(-1)).toMatch(/^GET .*review-queue\?status=pending$/),
    );
    expect(urls.some((u) => u.startsWith("POST"))).toBe(true);
    expect(urls).toHaveLength(3);
  });
});

// Each answer belongs to the filter it was asked for, and so does the next
// page's URL. An older answer once replaced a newer list.
describe("care-pathway review queue reloads", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  const queue = (ids: string[], cursor?: string) =>
    Response.json(
      { items: ids.map((id) => item(id)), total: ids.length },
      cursor
        ? {
            headers: {
              link: `</api/care-pathways/review-queue?cursor=${cursor}>; rel="next"`,
            },
          }
        : {},
    );

  /** An answer to give later. */
  function held() {
    let release!: (response: Response) => void;
    const response = new Promise<Response>((resolve) => (release = resolve));
    return { response, release };
  }

  /** Let a released answer reach the page. */
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

  /** Render the page over `reply`, which may hold an answer back. */
  function open(reply: (url: string) => Response | Promise<Response>) {
    vi.stubGlobal("fetch", async (input: unknown) => reply(String(input)));
    const view = render(Page);
    return {
      ...view,
      rows: () =>
        [
          ...view.container.querySelectorAll(
            ".queue tbody td:first-child a:first-child code",
          ),
        ].map((c) => c.textContent?.slice(0, 2)),
      more: () => view.queryByRole("button", { name: "Load more" }),
      filter: (value: string) =>
        fireEvent.change(view.container.querySelector("select")!, {
          target: { value },
        }),
    };
  }

  it("drops a page of the old filter that lands after the new list", async () => {
    const old = held();
    const { findByRole, rows, more, filter } = open((url) => {
      if (url.includes("cursor=c1")) return old.response;
      return url.includes("status=rejected")
        ? queue(["r9"])
        : queue(["r1"], "c1");
    });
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
    const { rows, more, filter } = open((url) => {
      if (url.includes("status=confirmed")) return slow.response;
      return url.includes("status=rejected") ? queue(["r9"]) : queue(["r1"]);
    });
    await waitFor(() => expect(rows()).toEqual(["r1"]));
    await filter("confirmed");
    await filter("rejected");
    await waitFor(() => expect(rows()).toEqual(["r9"]));

    slow.release(queue(["r2"], "c2"));
    await settle();
    expect(rows()).toEqual(["r9"]);
    expect(more()).toBeNull();
  });

  it("does not offer the old filter's next page while, or after, a reload fails", async () => {
    const slow = held();
    const { findByRole, more, filter } = open((url) =>
      url.includes("status=rejected") ? slow.response : queue(["r1"], "c1"),
    );
    await findByRole("button", { name: "Load more" });
    await filter("rejected");
    await settle();
    expect(more()).toBeNull();

    slow.release(new Response(null, { status: 503 }));
    await findByRole("alert");
    expect(more()).toBeNull();
  });

  it("reloads when a decision lands during a reload", async () => {
    const stale = held();
    const decision = held();
    let lists = 0;
    const { findAllByRole, findByRole, rows } = open((url) => {
      if (url.endsWith("/decision")) return decision.response;
      lists += 1;
      if (lists === 1) return queue(["r1", "r2"]);
      return lists === 2 ? stale.response : queue(["r2"]);
    });
    const [confirm] = await findAllByRole("button", {
      name: "Confirm duplicate",
    });
    await fireEvent.click(confirm!);
    await fireEvent.click(await findByRole("button", { name: "Refresh" }));
    decision.release(Response.json(item("r1", "confirmed")));
    await settle();
    // Read before the decision, so it still holds the decided pair.
    stale.release(queue(["r1", "r2"]));
    await settle();
    expect(rows()).toEqual(["r2"]);
  });
});
