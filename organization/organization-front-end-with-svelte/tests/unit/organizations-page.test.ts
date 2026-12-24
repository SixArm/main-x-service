// The site search once only filtered the rows already loaded, so it could not
// find an organization past the first page and nothing said so. With terms the
// page asks the service to search; either way it pages.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import { page } from "$app/state";
import OrganizationsPage from "../../src/routes/organizations/+page.svelte";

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
  return { page: { url: new SvelteURL("http://app.test/organizations") } };
});

const names = () =>
  ((seen.grid?.data ?? []) as { name: string }[]).map((r) => r.name);
const ref = (name: string) => ({ pid: `pid-${name}`, name });

/** The service: two pages of list, two of search. */
function stubService() {
  const urls: string[] = [];
  const answer = (rows: string[], next?: string) =>
    Response.json(
      rows.map(ref),
      next ? { headers: { link: `<${next}>; rel="next"` } } : {},
    );
  vi.stubGlobal("fetch", async (input: unknown) => {
    const url = String(input);
    urls.push(url.slice(url.indexOf("/api/organizations")));
    if (url.includes("cursor=l2")) return answer(["B", "C"]);
    if (url.includes("cursor=s2")) return answer(["Found late"]);
    if (url.includes("q=nothing")) return answer([]);
    if (url.includes("/search")) {
      return answer(["Found"], "/api/organizations/search?q=acme&cursor=s2");
    }
    return answer(["A", "B"], "/api/organizations?cursor=l2");
  });
  return urls;
}

describe("/organizations", () => {
  beforeEach(() => {
    seen.grid = null;
    page.url.search = "";
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("pages the list, holding each record once", async () => {
    const urls = stubService();
    const { findByRole, getByText, queryByRole } = render(OrganizationsPage);
    const more = await findByRole("button", { name: "Load more" });
    expect(names()).toEqual(["A", "B"]);
    getByText("2+");

    await fireEvent.click(more);
    await waitFor(() => expect(names()).toEqual(["A", "B", "C"]));
    expect(urls.at(-1)).toBe("/api/organizations?cursor=l2");
    expect(queryByRole("button", { name: "Load more" })).toBeNull();
  });

  it("asks the service to search, and pages the hits", async () => {
    page.url.search = "?acme%20trust";
    const urls = stubService();
    const { findByRole } = render(OrganizationsPage);
    const more = await findByRole("button", { name: "Load more" });
    expect(urls).toEqual(["/api/organizations/search?q=acme%20trust"]);
    // Every hit is shown, although no name here holds the terms: the
    // service also searches fields the list does not carry.
    expect(names()).toEqual(["Found"]);

    await fireEvent.click(more);
    await waitFor(() => expect(names()).toEqual(["Found", "Found late"]));
    expect(urls.at(-1)).toBe("/api/organizations/search?q=acme&cursor=s2");
  });

  it("searches again when the terms change under it", async () => {
    stubService();
    render(OrganizationsPage);
    await waitFor(() => expect(names()).toEqual(["A", "B"]));
    page.url.search = "?acme";
    await waitFor(() => expect(names()).toEqual(["Found"]));
    page.url.search = "";
    await waitFor(() => expect(names()).toEqual(["A", "B"]));
  });

  it("does not call the registry empty when a search finds nothing", async () => {
    page.url.search = "?nothing";
    stubService();
    const { findByText, queryByText } = render(OrganizationsPage);
    await findByText("0");
    expect(queryByText(/yet/)).toBeNull();
  });
});
