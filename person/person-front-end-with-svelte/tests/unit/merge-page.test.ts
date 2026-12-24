// The service answers a merge with `main_person: null` when the policy lets the
// caller merge the record but not read it. The page once read the survivor's id
// from there and failed; the merge record always has it.
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render } from "@testing-library/svelte";
import MergePage from "../../src/routes/persons/merge/+page.svelte";

vi.mock("$app/state", () => ({
  page: { url: new URL("http://app.test/persons/merge?main=m1&duplicate=d1") },
}));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("links to the survivor when the response withholds it", async () => {
  vi.stubGlobal("confirm", () => true);
  vi.stubGlobal("fetch", async () =>
    Response.json({
      merge_record: {
        id: "r1",
        main_person_id: "m1",
        duplicate_person_id: "d1",
        status: "completed",
        transferred_data: null,
        merged_at: "2026-12-24T09:00:00Z",
      },
      main_person: null,
    }),
  );
  const { getByRole, findByRole } = render(MergePage);
  await fireEvent.click(getByRole("button", { name: "Merge" }));
  const link = await findByRole("link", { name: /view/i });
  expect(link.getAttribute("href")).toBe("/persons/m1");
});
