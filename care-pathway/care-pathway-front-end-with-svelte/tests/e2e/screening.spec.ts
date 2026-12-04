// Screening reach & T-15d run chart smoke tests over a page.route-stubbed
// API (mirroring the Rust service contract; unmatched calls 404 loud).

import { test, expect, type Page } from "@playwright/test";

const PATHWAY_STANDARD = "11111111-1111-4111-8111-111111111111";
const PATHWAY_SMALL = "22222222-2222-4222-8222-222222222222";

const INSTRUMENTS = {
  note: "A screen is not a diagnosis.",
  instruments: [
    {
      id: "ipat",
      name: "Intensive care Psychological Assessment Tool (IPAT)",
      category: "mental_health",
      administration: "clinician",
      min: 0,
      max: 20,
      screen_at: 7,
      citation: "Wade DM et al. Crit Care 2014;18:519",
      licence: "unconfirmed",
      licence_note: "Published in open-access journal.",
      loinc: null,
    },
    {
      id: "ies_r",
      name: "Impact of Event Scale-Revised (IES-R)",
      category: "mental_health",
      administration: "self_report",
      min: 0,
      max: 88,
      screen_at: null,
      citation: "Weiss DS, Marmar CR (1997)",
      licence: "unconfirmed",
      licence_note: "No single author-endorsed threshold.",
      loinc: null,
    },
  ],
};

const ATTRITION = [
  {
    label: "enrolled_on_pathway",
    operation: "all instances",
    instances: 20,
    parent: null,
  },
  {
    label: "suppression",
    operation: "clears minimum cell count",
    instances: 20,
    parent: 0,
  },
];

async function stubScreeningApi(page: Page, seenUrls: string[]) {
  await page.route("**/api/**", async (route) => {
    const req = route.request();
    const url = new URL(req.url());
    const path = url.pathname.startsWith("/api/proxy")
      ? url.pathname.slice("/api/proxy".length)
      : url.pathname;
    seenUrls.push(`${path}${url.search}`);
    const json = (body: unknown) => route.fulfill({ json: body });

    if (path === "/api/care-pathways") {
      return json([
        { pid: PATHWAY_STANDARD, name: "ICU Follow-up Clinic" },
        { pid: PATHWAY_SMALL, name: "Small Pilot Clinic" },
      ]);
    }
    if (path === "/api/instances/instruments") {
      return json(INSTRUMENTS);
    }

    if (path === `/api/care-pathways/${PATHWAY_STANDARD}/screening`) {
      const instrument = url.searchParams.get("instrument") ?? "ipat";
      return json({
        as_of: "2026-12-03T00:00:00Z",
        pathway: { pid: PATHWAY_STANDARD, name: "ICU Follow-up Clinic" },
        instrument:
          instrument === "ies_r"
            ? { id: "ies_r", name: INSTRUMENTS.instruments[1]!.name, screen_at: null }
            : { id: "ipat", name: INSTRUMENTS.instruments[0]!.name, screen_at: 7 },
        anchor: "clock_start",
        window_days: null,
        status: "all",
        figures: {
          withheld: false,
          denominator: { enrolled: 20 },
          reach: { screened: 15, unscreened: 5, share: 0.75 },
          time_to_first_screen_days: { median: 2, p90: 6 },
          positive:
            instrument === "ies_r"
              ? null
              : { of_screened: 15, count: 6, share: 0.4 },
        },
        attrition: ATTRITION,
        note: "An instance with no screen is in the denominator.",
      });
    }

    if (path === `/api/care-pathways/${PATHWAY_SMALL}/screening`) {
      return json({
        as_of: "2026-12-03T00:00:00Z",
        pathway: { pid: PATHWAY_SMALL, name: "Small Pilot Clinic" },
        instrument: { id: "ipat", name: INSTRUMENTS.instruments[0]!.name, screen_at: 7 },
        anchor: "clock_start",
        window_days: null,
        status: "all",
        figures: {
          withheld: true,
          reason: "withheld: fewer than the minimum cell count",
          note: "reach and positive share are withheld together when any cell is small",
        },
        attrition: ATTRITION,
        note: "An instance with no screen is in the denominator.",
      });
    }

    if (path === `/api/care-pathways/${PATHWAY_SMALL}/screening/run-chart`) {
      return json({
        as_of: "2026-12-03T00:00:00Z",
        design: "uncontrolled_before_after",
        pathway: { pid: PATHWAY_SMALL, name: "Small Pilot Clinic" },
        instrument: { id: "ipat", name: INSTRUMENTS.instruments[0]!.name, screen_at: 7 },
        timepoint: null,
        status: "all",
        run_chart: {
          design: "uncontrolled_before_after",
          granularity: "month",
          center_line: null,
          periods: [
            {
              period: "2026-10",
              suppressed: true,
              reason: "withheld: fewer than the minimum cell count",
            },
          ],
        },
        split: null,
        attrition: ATTRITION,
        note: "Descriptive only.",
      });
    }

    if (path === `/api/care-pathways/${PATHWAY_STANDARD}/screening/run-chart`) {
      const splitOn = url.searchParams.get("split_on");
      return json({
        as_of: "2026-12-03T00:00:00Z",
        design: "uncontrolled_before_after",
        pathway: { pid: PATHWAY_STANDARD, name: "ICU Follow-up Clinic" },
        instrument: { id: "ipat", name: INSTRUMENTS.instruments[0]!.name, screen_at: 7 },
        timepoint: null,
        status: "all",
        run_chart: {
          design: "uncontrolled_before_after",
          granularity: "month",
          center_line: 0.45,
          periods: [
            {
              period: "2026-01",
              suppressed: false,
              eligible: 12,
              measured: 10,
              unmeasured: 2,
              positive: 6,
              response_rate: 10 / 12,
              positive_share: 0.6,
              ucl: 0.92,
              lcl: 0.0,
              special_cause: false,
              attrition_bias_flag: false,
            },
            {
              period: "2026-02",
              suppressed: true,
              reason: "withheld: fewer than the minimum cell count",
            },
            {
              period: "2026-03",
              suppressed: false,
              eligible: 12,
              measured: 6,
              unmeasured: 6,
              positive: 1,
              response_rate: 0.5,
              positive_share: 1 / 6,
              ucl: 0.9,
              lcl: 0.25,
              special_cause: true,
              attrition_bias_flag: true,
              attrition_note:
                "response rate and screen-positive share both fell versus the previous period",
            },
          ],
        },
        split: splitOn
          ? {
              mode: "enrolled_on",
              cutoff: splitOn,
              before: {
                suppressed: false,
                eligible: 12,
                measured: 10,
                unmeasured: 2,
                positive: 6,
                response_rate: 10 / 12,
                positive_share: 0.6,
              },
              after: {
                suppressed: true,
                reason: "withheld: fewer than the minimum cell count",
              },
            }
          : null,
        attrition: ATTRITION,
        note: "Uncontrolled before/after run chart with 3-sigma Shewhart p-chart limits.",
      });
    }

    return route.fulfill({ status: 404, json: { error: "unhandled", path } });
  });
}

test("/screening displays reach, positive share, run chart, attrition-bias alert, and design label", async ({
  page,
}) => {
  const seen: string[] = [];
  await stubScreeningApi(page, seen);

  await page.goto("/screening", { waitUntil: "networkidle" });
  await expect(page.getByTestId("reach-share")).toContainText("75.0%");
  await expect(page.getByTestId("positive-share")).toContainText("40.0%");
  await expect(page.getByTestId("run-chart-design")).toContainText(
    "uncontrolled_before_after",
  );
  await expect(page.getByTestId("run-chart-svg")).toBeVisible();
  await expect(page.getByTestId("attrition-bias-alert")).toContainText("2026-03");
  await expect(page.getByTestId("run-chart-table")).toContainText(
    "withheld: fewer than the minimum cell count",
  );
});

test("/screening labels withheld cohorts and skips run-chart call when instrument has no threshold", async ({
  page,
}) => {
  const seen: string[] = [];
  await stubScreeningApi(page, seen);

  await page.goto("/screening", { waitUntil: "networkidle" });
  await page.getByTestId("screening-pathway").selectOption(PATHWAY_SMALL);
  await expect(page.getByTestId("screening-withheld")).toContainText(
    "withheld: fewer than the minimum cell count",
  );
  await expect(page.getByTestId("run-chart-design")).toContainText(
    "uncontrolled_before_after",
  );

  seen.length = 0;
  await page.getByTestId("screening-pathway").selectOption(PATHWAY_STANDARD);
  await page.getByTestId("screening-instrument").selectOption("ies_r");
  await expect(page.getByTestId("run-chart-no-threshold")).toBeVisible();
  await expect(page.getByTestId("run-chart-design")).toContainText(
    "uncontrolled_before_after",
  );
  expect(
    seen.some((u) => u.includes("/screening/run-chart?instrument=ies_r")),
  ).toBe(false);
});

test("/screening supports enrolment-date split_on comparison with secondary suppression", async ({
  page,
}) => {
  const seen: string[] = [];
  await stubScreeningApi(page, seen);

  await page.goto("/screening", { waitUntil: "networkidle" });
  await page.getByTestId("run-chart-split-mode").selectOption("enrolled_on");
  await page.getByTestId("run-chart-split-on").fill("2026-02-01");
  await page.getByTestId("screening-apply").click();

  await expect(page.getByTestId("run-chart-split")).toBeVisible();
  await expect(page.getByTestId("split-before")).toContainText("60.0%");
  await expect(page.getByTestId("split-after")).toContainText(
    "withheld: fewer than the minimum cell count",
  );
  expect(seen.some((u) => u.includes("split_on=2026-02-01"))).toBe(true);
});
