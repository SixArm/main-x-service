// `POST /api/things/match` takes a thing and answers every candidate it
// scored; it has no threshold. The page applies the threshold itself, so
// changing it needs no second request.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import MatchPage from "../../src/routes/things/match/+page.svelte";

const candidate = (name: string, score: number) => ({
  thing: { id: `id-${name}`, name },
  score,
  confidence: "possible",
});

describe("thing match page", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("filters by the threshold in the browser, and does not send it", async () => {
    const bodies: Record<string, unknown>[] = [];
    vi.stubGlobal("fetch", async (_url: unknown, init?: RequestInit) => {
      bodies.push(JSON.parse(String(init?.body)));
      return Response.json([candidate("Strong", 0.9), candidate("Weak", 0.4)]);
    });
    const { container } = render(MatchPage);
    const input = (id: string) =>
      container.querySelector<HTMLInputElement>(`#${id}`)!;
    const names = () =>
      [...container.querySelectorAll(".result strong")].map((n) =>
        n.textContent?.trim(),
      );

    await fireEvent.input(input("m-name"), { target: { value: "Strong" } });
    await fireEvent.submit(container.querySelector("form")!);
    await waitFor(() => expect(names()).not.toEqual([]));
    expect(names()).toEqual(["Strong"]);
    expect(bodies[0]).toMatchObject({ name: "Strong" });
    expect(bodies[0]).not.toHaveProperty("threshold");

    await fireEvent.input(input("m-threshold"), { target: { value: "0.3" } });
    expect(names()).toEqual(["Strong", "Weak"]);
    expect(bodies).toHaveLength(1);
  });
});
