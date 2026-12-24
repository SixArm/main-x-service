// The home list pages by the service's signed cursor. An answer that arrived
// after a newer search once replaced that search's rows, and a case created
// between two pages repeated a row, which stopped the list with an error.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import Dashboard from "../../src/lib/components/Dashboard.svelte";

const hits = (ids: string[], cursor?: string) =>
  Response.json(
    ids.map((pid) => ({ pid, title: `Case ${pid}` })),
    cursor
      ? { headers: { link: `</api/cases?cursor=${cursor}>; rel="next"` } }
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

/** Render the list over `reply`, which may hold an answer back. */
function open(reply: (url: string) => Response | Promise<Response>) {
  vi.stubGlobal("fetch", async (input: unknown) => reply(String(input)));
  const view = render(Dashboard);
  return {
    ...view,
    rows: () =>
      [...view.container.querySelectorAll("li code")].map((c) => c.textContent),
    more: () => view.queryByRole("button", { name: "Load more" }),
    search: async (value: string) => {
      await fireEvent.input(view.getByRole("searchbox"), { target: { value } });
      await fireEvent.submit(view.getByRole("search"));
    },
  };
}

describe("case home list", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("loads the next page on request, holding each case once", async () => {
    const { findByRole, rows, more } = open((url) =>
      url.includes("cursor=c1") ? hits(["r2", "r3"]) : hits(["r1", "r2"], "c1"),
    );
    await fireEvent.click(await findByRole("button", { name: "Load more" }));
    await waitFor(() => expect(rows()).toEqual(["r1", "r2", "r3"]));
    expect(more()).toBeNull();
  });

  it("drops a page of the old search that lands after the new one", async () => {
    const old = held();
    const { findByRole, rows, more, search } = open((url) => {
      if (url.includes("cursor=c1")) return old.response;
      return url.includes("q=new") ? hits(["r9"]) : hits(["r1"], "c1");
    });
    await fireEvent.click(await findByRole("button", { name: "Load more" }));
    await search("new");
    await waitFor(() => expect(rows()).toEqual(["r9"]));

    old.release(hits(["r2"], "c2"));
    await settle();
    expect(rows()).toEqual(["r9"]);
    expect(more()).toBeNull();
  });

  it("keeps the newer search's rows when the older answer lands last", async () => {
    const slow = held();
    const { rows, more, search } = open((url) => {
      if (url.includes("q=slow")) return slow.response;
      return url.includes("q=new") ? hits(["r9"]) : hits(["r1"]);
    });
    await waitFor(() => expect(rows()).toEqual(["r1"]));
    await search("slow");
    await search("new");
    await waitFor(() => expect(rows()).toEqual(["r9"]));

    slow.release(hits(["r2"], "c2"));
    await settle();
    expect(rows()).toEqual(["r9"]);
    expect(more()).toBeNull();
  });

  it("does not call the registry empty when a search finds nothing", async () => {
    const { findByText, queryByText, rows, search } = open((url) =>
      url.includes("/search") ? hits([]) : hits(["r1"]),
    );
    await waitFor(() => expect(rows()).toEqual(["r1"]));
    await search("nothing");
    await findByText("0");
    expect(queryByText(/No cases yet/)).toBeNull();
  });
});
