// The cases index once loaded the first page of the list and filtered that,
// so the site search could not find a case past row 100 and nothing said so.
// With terms it asks the service to search; either way it pages.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import { page } from "$app/state";
import CasesPage from "../../src/routes/cases/+page.svelte";

type Props = { data: { name: string }[]; children?: (anchor: unknown) => void };
const seen = vi.hoisted(() => ({ grid: null as null | { data: unknown } }));

// The grid needs a real layout engine; keep the rows it is given.
vi.mock("@svar-ui/svelte-grid", () => ({
  Grid: (_: unknown, props: Props) => void (seen.grid = props),
  Willow: (anchor: unknown, props: Props) => props.children?.(anchor),
}));
vi.mock("@svar-ui/svelte-filter", () => ({
  FilterBar: () => {},
  Willow: (anchor: unknown, props: Props) => props.children?.(anchor),
  createArrayFilter: () => (rows: unknown) => rows,
}));
vi.mock("$app/state", async () => {
  const { SvelteURL } = await import("svelte/reactivity");
  return { page: { url: new SvelteURL("http://app.test/cases") } };
});

const titles = () =>
  ((seen.grid?.data ?? []) as { name: string }[]).map((r) => r.name);
const ref = (title: string) => ({ pid: `pid-${title}`, title });

/** The service: two pages of list, two of search. */
function stubCases() {
  const urls: string[] = [];
  const answer = (titles: string[], next?: string) =>
    Response.json(
      titles.map(ref),
      next ? { headers: { link: `<${next}>; rel="next"` } } : {},
    );
  vi.stubGlobal("fetch", async (input: unknown) => {
    const url = String(input);
    urls.push(url.slice(url.indexOf("/api/cases")));
    if (url.includes("cursor=l2")) return answer(["B", "C"]);
    if (url.includes("cursor=s2")) return answer(["Found late"]);
    if (url.includes("q=nothing")) return answer([]);
    if (url.includes("/search")) {
      return answer(["Found"], "/api/cases/search?q=housing&cursor=s2");
    }
    return answer(["A", "B"], "/api/cases?cursor=l2");
  });
  return urls;
}

describe("/cases", () => {
  beforeEach(() => {
    seen.grid = null;
    page.url.search = "";
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("pages the list, holding each case once", async () => {
    const urls = stubCases();
    const { findByRole, getByText, queryByRole } = render(CasesPage);
    const more = await findByRole("button", { name: "Load more" });
    expect(titles()).toEqual(["A", "B"]);
    getByText("2+");

    await fireEvent.click(more);
    await waitFor(() => expect(titles()).toEqual(["A", "B", "C"]));
    expect(urls.at(-1)).toBe("/api/cases?cursor=l2");
    expect(queryByRole("button", { name: "Load more" })).toBeNull();
    getByText("3");
  });

  it("asks the service to search, and pages the hits", async () => {
    page.url.search = "?housing%20appeal";
    const urls = stubCases();
    const { findByRole } = render(CasesPage);
    const more = await findByRole("button", { name: "Load more" });
    expect(urls).toEqual(["/api/cases/search?q=housing+appeal"]);
    expect(titles()).toEqual(["Found"]);

    await fireEvent.click(more);
    await waitFor(() => expect(titles()).toEqual(["Found", "Found late"]));
  });

  it("searches again when the terms change under it", async () => {
    stubCases();
    render(CasesPage);
    await waitFor(() => expect(titles()).toEqual(["A", "B"]));
    page.url.search = "?housing";
    await waitFor(() => expect(titles()).toEqual(["Found"]));
  });

  it("does not call the registry empty when a search finds nothing", async () => {
    page.url.search = "?nothing";
    stubCases();
    const { findByText, queryByText } = render(CasesPage);
    await findByText("0");
    expect(queryByText(/No cases yet/)).toBeNull();
  });
});
