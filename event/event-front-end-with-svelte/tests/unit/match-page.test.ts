// The match endpoint requires `start_date` (`MatchRequest` in
// src/api/rest/handlers.rs), so the form must ask for it, not let the
// service refuse the request.
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render } from "@testing-library/svelte";
import MatchPage from "../../src/routes/events/match/+page.svelte";

describe("event match page", () => {
  afterEach(cleanup);

  it("requires the start, and leaves the end optional", () => {
    const { container } = render(MatchPage);
    const input = (id: string) =>
      container.querySelector<HTMLInputElement>(`#${id}`)!;
    expect(input("m-start").required).toBe(true);
    expect(input("m-end").required).toBe(false);
  });
});
