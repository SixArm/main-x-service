// The service names the per-component scores `score_breakdown`
// (`MatchResponse` in src/api/rest/handlers.rs), so that is the field the
// result list must read. It once read `breakdown` and showed no scores.
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render } from "@testing-library/svelte";
import MatchResultsList from "../../src/lib/components/MatchResultsList.svelte";
import type { MatchResult } from "../../src/lib/api/types";

const result = (scores: unknown) =>
  ({
    event: {
      id: "0c4f1e2a-0000-4000-8000-000000000001",
      name: "Annual conference",
      start_date: "2026-05-01T09:00:00Z",
    },
    score: 0.91,
    quality: "probable",
    score_breakdown: scores,
  }) as unknown as MatchResult;

describe("MatchResultsList", () => {
  afterEach(cleanup);

  it("shows the component scores the service sends", () => {
    const { container } = render(MatchResultsList, {
      results: [result({ name_score: 0.94, address_score: null })],
    });
    const items = [...container.querySelectorAll(".breakdown li")].map((li) =>
      li.textContent?.replace(/\s+/g, " ").trim(),
    );
    // A component the matcher did not score is left out, not shown as 0%.
    expect(items).toEqual(["name_score: 94%"]);
  });

  it("shows no breakdown when the service sends none", () => {
    const { container } = render(MatchResultsList, { results: [result(null)] });
    expect(container.querySelector("details")).toBeNull();
  });
});
