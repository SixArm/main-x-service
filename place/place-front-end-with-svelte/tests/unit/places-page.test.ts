// The list pages by the service's signed cursor, whose URL carries the search
// it was made for. An answer that arrived after a newer search once joined or
// replaced that search's rows, and brought Load more back for the old one.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import { page } from "$app/state";
import PlacesPage from "../../src/routes/places/+page.svelte";

const seen = vi.hoisted(() => ({
  grid: null as null | { places: { id: string }[] },
}));

// The grid needs a real layout engine; keep the rows it is given.
vi.mock("#lib/components/PlaceGrid.svelte", () => ({
  default: (_: unknown, props: typeof seen.grid) => void (seen.grid = props),
}));
vi.mock("$app/state", async () => {
  const { SvelteURL } = await import("svelte/reactivity");
  return { page: { url: new SvelteURL("http://app.test/places") } };
});

const rows = () => (seen.grid?.places ?? []).map((r) => r.id);
const hits = (ids: string[], cursor?: string) =>
  Response.json(
    ids.map((id) => ({ id, name: id })),
    cursor
      ? {
          headers: {
            link: `</api/places/search?cursor=${cursor}>; rel="next"`,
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
  const view = render(PlacesPage);
  return {
    ...view,
    more: () => view.queryByRole("button", { name: "Load more" }),
  };
}

describe("/places paging", () => {
  beforeEach(() => {
    seen.grid = null;
    page.url.search = "";
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("loads the next page on request, holding each place once", async () => {
    // The second page repeats a row, as it does when one is created between
    // the two fetches.
    const { findByRole, more } = open((url) =>
      url.includes("cursor=c1") ? hits(["r2", "r3"]) : hits(["r1", "r2"], "c1"),
    );
    await fireEvent.click(await findByRole("button", { name: "Load more" }));
    await waitFor(() => expect(rows()).toEqual(["r1", "r2", "r3"]));
    expect(more()).toBeNull();
  });

  it("drops a page of the old search that lands after the new one", async () => {
    const old = held();
    const { findByRole, more } = open((url) => {
      if (url.includes("cursor=c1")) return old.response;
      return url.includes("q=new") ? hits(["r9"]) : hits(["r1"], "c1");
    });
    await fireEvent.click(await findByRole("button", { name: "Load more" }));
    page.url.search = "?new";
    await waitFor(() => expect(rows()).toEqual(["r9"]));

    old.release(hits(["r2"], "c2"));
    await settle();
    expect(rows()).toEqual(["r9"]);
    expect(more()).toBeNull();
  });

  it("keeps the newer search's rows when the older answer lands last", async () => {
    const slow = held();
    const { more } = open((url) => {
      if (url.includes("q=slow")) return slow.response;
      return url.includes("q=new") ? hits(["r9"]) : hits(["r1"]);
    });
    await waitFor(() => expect(rows()).toEqual(["r1"]));
    page.url.search = "?slow";
    await settle();
    page.url.search = "?new";
    await waitFor(() => expect(rows()).toEqual(["r9"]));

    slow.release(hits(["r2"], "c2"));
    await settle();
    expect(rows()).toEqual(["r9"]);
    expect(more()).toBeNull();
  });

  it("does not offer the old search's next page while the new one loads", async () => {
    const slow = held();
    const { findByRole, more } = open((url) =>
      url.includes("q=new") ? slow.response : hits(["r1"], "c1"),
    );
    await findByRole("button", { name: "Load more" });
    page.url.search = "?new";
    await settle();
    expect(more()).toBeNull();

    slow.release(hits(["r9"], "c9"));
    await waitFor(() => expect(rows()).toEqual(["r9"]));
    expect(more()).not.toBeNull();
  });

  it("shows no unmasked row that lands after masking is turned on", async () => {
    const unmasked = held();
    const { findByRole, getByLabelText, more } = open((url) => {
      if (url.includes("cursor=c1")) return unmasked.response;
      return url.includes("mask_sensitive=true")
        ? hits(["m1"])
        : hits(["r1"], "c1");
    });
    await fireEvent.click(await findByRole("button", { name: "Load more" }));
    await fireEvent.click(getByLabelText(/mask/i));
    await waitFor(() => expect(rows()).toEqual(["m1"]));

    unmasked.release(hits(["r2"], "c2"));
    await settle();
    expect(rows()).toEqual(["m1"]);
    expect(more()).toBeNull();
  });

  it("keeps the typed search when masking is turned on", async () => {
    const { getByLabelText, getByRole } = open((url) => {
      const masked = url.includes("mask_sensitive=true") ? "m" : "r";
      return hits([`${masked}-${url.includes("q=typed") ? "hit" : "all"}`]);
    });
    await waitFor(() => expect(rows()).toEqual(["r-all"]));
    const box = getByRole("searchbox") as HTMLInputElement;
    await fireEvent.input(box, { target: { value: "typed" } });
    await fireEvent.submit(getByRole("search"));
    await waitFor(() => expect(rows()).toEqual(["r-hit"]));

    await fireEvent.click(getByLabelText(/mask/i));
    await settle();
    expect(rows()).toEqual(["m-hit"]);
    expect(box.value).toBe("typed");
  });
});
