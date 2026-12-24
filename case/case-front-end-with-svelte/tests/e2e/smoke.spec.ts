import { test, expect, type Page } from "@playwright/test";

// Smoke tests over the four routes. The backend is stubbed so a broken
// endpoint contract (wrong path / method) surfaces as an unhandled
// request and a failing assertion, without needing the Rust service.

// Fixed pid + canned case used by both the route stubs and the assertions.
const PID = "11111111-1111-4111-8111-111111111111";

const CASE = {
  title: "Housing benefit appeal",
  case_number: "2026-HB-0042",
  agency_id: "agency-1",
  agency_name: "City Housing Office",
  case_type: "Housing",
  status: "Open",
  priority: "Normal",
  opened_date: "2026-01-15",
  alternate_titles: [],
  subjects: ["claimant-7"],
  keywords: ["housing"],
  identifiers: [{ scheme: "Docket", value: "HB-2026-0042" }],
  same_as: [],
  in_language: ["en"],
};

/** Stub every `/api/cases*` call so the SPA renders offline. */
async function stubApi(page: Page) {
  await page.route("**/api/cases**", async (route) => {
    const req = route.request();
    const url = new URL(req.url());
    const method = req.method();
    // The browser calls the same-origin BFF proxy (`/api/proxy/...`), which
    // forwards to the case service at the unprefixed path — so the actual
    // request `pathname` is `/api/proxy/api/cases`, not `/api/cases`. Strip
    // the proxy prefix before dispatching so the (path, method) comparisons
    // below match the real service path the client believes it is calling.
    const path = url.pathname.replace(/^\/api\/proxy/, "");

    // Dispatch by (path, method) mirroring the real endpoint contract; any
    // unmatched request falls through to a 404 so contract drift fails loud.
    if (path === "/api/cases" && method === "GET") {
      return route.fulfill({ json: [{ pid: PID, title: CASE.title }] });
    }
    if (path === "/api/cases" && method === "POST") {
      return route.fulfill({ json: { pid: PID, title: CASE.title } });
    }
    if (path.endsWith("/check-duplicates")) {
      return route.fulfill({ json: [] });
    }
    // Merge history for the `/merge` route (raw `merge_records` rows).
    if (path === "/api/cases/merges/recent" && method === "GET") {
      return route.fulfill({ json: [] });
    }
    if (path === "/api/cases/merge" && method === "POST") {
      return route.fulfill({
        json: { main_pid: PID, duplicate_pid: PID, main: CASE },
      });
    }
    // Cross-service links (`subject_of`) on the detail route. Empty by
    // default so the panel renders its empty state; a POST echoes back a
    // stored edge.
    if (path === `/api/cases/${PID}/links` && method === "GET") {
      return route.fulfill({ json: [] });
    }
    if (path === `/api/cases/${PID}/links` && method === "POST") {
      return route.fulfill({
        json: {
          id: "edge-1",
          from_ref: `case:${PID}`,
          kind: "subject_of",
          to_ref: "person:0c4f1e2a-0000-4000-8000-000000000000",
          role: null,
          confidence: 1.0,
          provenance: "operator",
          valid_from: null,
          valid_to: null,
        },
      });
    }
    if (path === `/api/cases/${PID}` && method === "GET") {
      return route.fulfill({ json: CASE });
    }
    if (path === `/api/cases/${PID}` && method === "PUT") {
      return route.fulfill({ json: { pid: PID, title: CASE.title } });
    }
    if (path === `/api/cases/${PID}` && method === "DELETE") {
      return route.fulfill({ status: 200, body: "" });
    }
    return route.fulfill({ status: 404, json: { error: "unhandled in stub" } });
  });
}

// The signed-in home is the cases dashboard; an anonymous visitor gets the
// splash. The BFF only checks the session cookie's presence server-side (the
// stubbed backend accepts anything), so seed one for every test but the
// splash one, which clears it.
test.beforeEach(async ({ page, context }) => {
  await context.addCookies([
    {
      name: "__Host-mxi_session",
      value: "e2e-session",
      domain: "localhost",
      path: "/",
      secure: true,
    },
  ]);
  await stubApi(page);
});

// Pins: an anonymous visitor sees the splash (no dashboard, no API fetch),
// with a sign-in link in the header and a hero call to action.
test("anonymous home shows the splash", async ({ page, context }) => {
  await context.clearCookies();
  await page.goto("/", { waitUntil: "networkidle" });
  await expect(
    page.getByRole("heading", { level: 1, name: /One clear record/ }),
  ).toBeVisible();
  await expect(
    page.getByRole("link", { name: "Sign in" }).first(),
  ).toBeVisible();
  await expect(page.getByText("Housing benefit appeal")).toHaveCount(0);
});

// Pins: the list route fetches and shows the seeded case title.
test("list page renders the seeded case", async ({ page }) => {
  await page.goto("/", { waitUntil: "networkidle" });
  await expect(page.getByRole("heading", { name: "Cases" })).toBeVisible();
  await expect(page.getByText("Housing benefit appeal")).toBeVisible();
});

// Pins: the create route renders the empty form.
test("new page shows the create form", async ({ page }) => {
  await page.goto("/new", { waitUntil: "networkidle" });
  await expect(page.getByRole("heading", { name: "New case" })).toBeVisible();
});

// Pins: the detail route fetches the case and shows its title heading.
test("detail page renders the fetched case", async ({ page }) => {
  await page.goto(`/${PID}`, { waitUntil: "networkidle" });
  await expect(
    page.getByRole("heading", { name: "Housing benefit appeal" }),
  ).toBeVisible();
});

// Pins: the detail route carries the cross-service links panel — the
// `subject_of` (case → person) section. With no edges stubbed it shows its
// empty state and the record-a-subject form.
test("detail page shows the subject-of links panel", async ({ page }) => {
  await page.goto(`/${PID}`, { waitUntil: "networkidle" });
  await expect(
    page.getByRole("heading", { name: "Subject of this case" }),
  ).toBeVisible();
  await expect(page.getByTestId("links-to-ref")).toBeVisible();
  await expect(page.getByTestId("links-empty")).toHaveText(
    "No subject recorded yet.",
  );
  // The panel never offers a kind picker: a case may originate only
  // `subject_of`, so the kind is fixed rather than chosen.
  await expect(page.getByTestId("links-panel").locator("select")).toHaveCount(
    0,
  );
});

// Pins: the edit route loads the case and renders the edit form.
test("edit page renders the edit form", async ({ page }) => {
  await page.goto(`/${PID}/edit`, { waitUntil: "networkidle" });
  await expect(page.getByRole("heading", { name: "Edit case" })).toBeVisible();
});

// Pins: the merge route renders its heading and both id inputs.
test("merge page shows the merge form", async ({ page }) => {
  await page.goto("/merge", { waitUntil: "networkidle" });
  await expect(
    page.getByRole("heading", { name: "Merge cases" }),
  ).toBeVisible();
  await expect(page.getByTestId("merge-main")).toBeVisible();
  await expect(page.getByTestId("merge-duplicate")).toBeVisible();
  // With no history the empty-state line stands in for the table.
  await expect(page.getByText("No merges recorded yet.")).toBeVisible();
});

// Pins: the merge route is reachable from the nav on another page. The
// primary nav is collapsed behind the hamburger at every width, so open it
// before asserting the link is visible.
test("nav exposes the merge link", async ({ page }) => {
  await page.goto("/", { waitUntil: "networkidle" });
  await page.getByRole("button", { name: "Toggle navigation" }).click();
  await expect(page.getByRole("link", { name: "Merge" })).toBeVisible();
});

// Pins: spec §13 T-11 — the list route's search box actually runs a
// search and swaps the rendered results, not merely that the box exists.
// A blank query on mount hits the plain list (stubbed above); submitting
// a query must hit `/api/cases/search?q=...` instead and show only its
// hits.
test("search box runs a search and shows its results", async ({ page }) => {
  await page.route("**/api/cases/search**", async (route) => {
    const url = new URL(route.request().url());
    expect(url.searchParams.get("q")).toBe("housing");
    return route.fulfill({
      json: [{ pid: PID, title: "Housing benefit appeal (search hit)" }],
    });
  });
  await page.goto("/", { waitUntil: "networkidle" });
  await expect(page.getByText("Housing benefit appeal")).toBeVisible();
  // Scoped to <main>: the layout's PickerBar renders its own search box.
  const main = page.getByRole("main");
  await main.getByRole("searchbox").fill("housing");
  await main.getByRole("button", { name: "Search" }).click();
  await expect(
    page.getByText("Housing benefit appeal (search hit)"),
  ).toBeVisible();
});

// Pins: spec §13 T-11 — the system-wide activity route renders both the
// recent-audit and recent-events panels from their own endpoints.
test("activity page shows recent audit entries and events", async ({
  page,
}) => {
  await page.route("**/api/cases/audit/recent", async (route) =>
    route.fulfill({
      json: [
        {
          id: 1,
          entity_pid: PID,
          action: "created",
          actor: null,
          created_at: "2026-01-15T10:00:00Z",
        },
      ],
    }),
  );
  await page.route("**/api/cases/events/recent", async (route) =>
    route.fulfill({
      json: [{ kind: "created", pid: PID, name: CASE.title, seq: 1 }],
    }),
  );
  await page.goto("/audit", { waitUntil: "networkidle" });
  await expect(
    page.getByRole("heading", { name: "Recent activity" }),
  ).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "Recent audit entries" }),
  ).toBeVisible();
  await expect(page.getByRole("link", { name: PID })).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "Recent events" }),
  ).toBeVisible();
  await expect(page.getByRole("link", { name: CASE.title })).toBeVisible();
});

// Pins: spec §6.6 — check-duplicates excludes the record itself. The stub
// returns the current record (same pid) plus one other hit; only the other
// must surface in the "Potential duplicates" list.
test("detail check-duplicates hides the record itself (self-exclusion)", async ({
  page,
}) => {
  const OTHER = "22222222-2222-4222-8222-222222222222";
  await page.route("**/api/cases/check-duplicates", async (route) =>
    route.fulfill({
      json: [
        // The record itself — must be filtered out (h.pid === pid).
        {
          pid: PID,
          title: CASE.title,
          score: 1.0,
          confidence: "Certain",
          is_match: true,
        },
        // A genuine other candidate — must remain.
        {
          pid: OTHER,
          title: "Housing benefit review",
          score: 0.91,
          confidence: "Probable",
          is_match: true,
        },
      ],
    }),
  );
  await page.goto(`/${PID}`, { waitUntil: "networkidle" });
  await page.getByRole("button", { name: "Check duplicates" }).click();
  await expect(
    page.getByRole("heading", { name: "Potential duplicates" }),
  ).toBeVisible();
  // The other candidate is listed.
  await expect(page.getByText("Housing benefit review")).toBeVisible();
  // The record itself is not echoed back as its own duplicate. Scope to the
  // duplicates list so the page's own <h1> title is not matched.
  await expect(page.locator("h2 ~ ul a")).toHaveCount(1);
  await expect(page.locator("h2 ~ ul a")).toHaveText("Housing benefit review");
});

test("/tour renders anonymously with seven sections", async ({ page }) => {
  await page.goto("/tour");
  await expect(page).toHaveURL(/\/tour$/);
  await expect(page.locator(".sections > section:not(.closing)")).toHaveCount(7);
});

// A case whose status has no column of its own sits in an extra column. A
// real drag in or out of it, or within a card's own column, must write nothing
// and leave the card where it was; the last drag shows that the same gesture
// does write between statuses.
test("board writes only a drag that changes a status", async ({ page }) => {
  const cases: Record<string, { title: string; status: unknown }> = {
    "case-open": { title: "Open case", status: "Open" },
    "case-custom": {
      title: "Tribunal case",
      status: { Custom: "Awaiting tribunal" },
    },
  };
  const puts: { pid: string; status: unknown }[] = [];
  await page.route("**/api/proxy/api/cases**", async (route) => {
    const pid = new URL(route.request().url()).pathname.split("/")[5];
    if (!pid) {
      return route.fulfill({
        json: Object.entries(cases).map(([p, c]) => ({
          pid: p,
          title: c.title,
        })),
      });
    }
    const record = cases[pid];
    if (route.request().method() === "PUT" && record) {
      record.status = route.request().postDataJSON().status;
      puts.push({ pid, status: record.status });
    }
    return route.fulfill({ json: record });
  });
  // Wide enough for all seven columns, so no drop depends on scrolling.
  await page.setViewportSize({ width: 2600, height: 1000 });
  await page.goto("/board", { waitUntil: "networkidle" });

  const column = (id: string) =>
    page.locator(`[data-kanban-column-cards$="${id}"]`);
  const card = (title: string, id: string) =>
    column(id).getByText(title, { exact: true });
  const drag = async (title: string, from: string, to: string) => {
    const start = (await card(title, from).boundingBox())!;
    const end = (await column(to).boundingBox())!;
    await page.mouse.move(start.x + 5, start.y + 5);
    await page.mouse.down();
    await page.mouse.move(end.x + end.width / 2, end.y + end.height / 2, {
      steps: 10,
    });
    await page.mouse.up();
  };

  await expect(card("Tribunal case", "other")).toBeVisible();
  await expect(column("other").getByText("Awaiting tribunal")).toBeVisible();
  await expect(page.getByTestId("board-other-notice")).toBeVisible();

  await drag("Tribunal case", "other", "Open");
  await drag("Open case", "Open", "other");
  await drag("Open case", "Open", "Open");
  await expect(card("Tribunal case", "other")).toBeVisible();
  await expect(card("Open case", "Open")).toBeVisible();

  await drag("Open case", "Open", "Pending");
  await expect(card("Open case", "Pending")).toBeVisible();
  await expect
    .poll(() => puts)
    .toEqual([{ pid: "case-open", status: "Pending" }]);
});
