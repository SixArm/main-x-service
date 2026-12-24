// The board must not hide a case without saying so. It loads one page, and
// says when the service has more; and a case whose status has no column of its
// own once vanished, where now it has a column that takes no moves.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, waitFor } from "@testing-library/svelte";
import BoardPage from "../../src/routes/board/+page.svelte";

type Move = { id: string; column?: string };
type Board = {
  cards: { id: string; status: string; description: string }[];
  columns: { id: string; label: string }[];
  init: (api: unknown) => void;
};
const seen = vi.hoisted(() => ({ board: null as unknown }));

// The board itself needs a real layout engine; keep what it is given.
vi.mock("@svar-ui/svelte-kanban", () => ({
  Kanban: (_: unknown, props: unknown) => void (seen.board = props),
  Willow: (anchor: unknown, props: { children?: (a: unknown) => void }) =>
    props.children?.(anchor),
  getCardShape: () => ({}),
}));

function stubCases(link?: string) {
  vi.stubGlobal("fetch", async (input: unknown) =>
    String(input).includes("/api/cases/")
      ? Response.json({ title: "Appeal", status: "Open" })
      : Response.json(
          [{ pid: "p1", title: "Appeal" }],
          link ? { headers: { link } } : {},
        ),
  );
}

describe("/board truncation notice", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("says so when another page exists", async () => {
    stubCases('</api/cases?limit=100&cursor=c1>; rel="next"');
    const { findByTestId } = render(BoardPage);
    expect(
      (await findByTestId("board-truncation-notice")).textContent,
    ).toContain("1");
  });

  it("says nothing when this page is everything", async () => {
    stubCases();
    const { findByTestId, queryByTestId } = render(BoardPage);
    await findByTestId("case-board");
    await waitFor(() =>
      expect(queryByTestId("board-truncation-notice")).toBeNull(),
    );
  });
});

describe("/board statuses without a column", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  /** One case per status, its pid naming it; returns the PUTs sent. */
  function stubStatuses(statuses: Record<string, unknown>) {
    const puts: { pid: string; status: unknown }[] = [];
    vi.stubGlobal("fetch", async (input: unknown, init?: RequestInit) => {
      const pid = /\/api\/cases\/([^/?]+)/.exec(String(input))?.[1];
      if (!pid) {
        return Response.json(
          Object.keys(statuses).map((p) => ({ pid: p, title: p })),
        );
      }
      if (init?.method === "PUT") {
        const { status } = JSON.parse(String(init.body));
        puts.push({ pid, status });
      }
      return Response.json({
        title: pid,
        case_number: `no-${pid}`,
        status: statuses[pid],
      });
    });
    return puts;
  }

  const board = () => seen.board as Board;

  /** Drop a card, as SVAR's event bus does: intercepts, then handlers. */
  function drop(move: Move): boolean {
    const intercepts: ((ev: Move) => unknown)[] = [];
    const handlers: ((ev: Move) => unknown)[] = [];
    board().init({
      intercept: (_: string, cb: (ev: Move) => unknown) => intercepts.push(cb),
      on: (_: string, cb: (ev: Move) => unknown) => handlers.push(cb),
    });
    return ![...intercepts, ...handlers].some((cb) => cb(move) === false);
  }

  it("shows every such case in one extra column", async () => {
    stubStatuses({
      open: "Open",
      custom: { Custom: "Awaiting tribunal" },
      rejected: "Rejected",
      none: null,
    });
    const { findByTestId } = render(BoardPage);
    await findByTestId("board-other-notice");
    expect(board().columns).toHaveLength(7);
    expect(board().columns.at(-1)).toMatchObject({
      id: "other",
      label: "Other statuses",
    });
    const cards = Object.fromEntries(
      board().cards.map((c) => [c.id, [c.status, c.description]]),
    );
    expect(cards).toEqual({
      open: ["Open", "no-open"],
      custom: ["other", "no-custom · Awaiting tribunal"],
      rejected: ["other", "no-rejected · Rejected"],
      none: ["other", "no-none"],
    });
  });

  it("has no extra column when every case has its own", async () => {
    stubStatuses({ open: "Open" });
    const { findByTestId, queryByTestId } = render(BoardPage);
    await findByTestId("case-board");
    expect(board().columns).toHaveLength(6);
    expect(queryByTestId("board-other-notice")).toBeNull();
  });

  it("refuses a move into or out of the extra column", async () => {
    const puts = stubStatuses({
      open: "Open",
      custom: { Custom: "Awaiting tribunal" },
    });
    const { findByTestId } = render(BoardPage);
    await findByTestId("case-board");
    expect(drop({ id: "open", column: "other" })).toBe(false);
    expect(drop({ id: "custom", column: "Open" })).toBe(false);
    expect(drop({ id: "custom", column: "other" })).toBe(false);
    expect(puts).toEqual([]);

    expect(drop({ id: "open", column: "Pending" })).toBe(true);
    await waitFor(() =>
      expect(puts).toEqual([{ pid: "open", status: "Pending" }]),
    );
  });

  it("writes nothing for a drop on the card's own column", async () => {
    const puts = stubStatuses({ open: "Open" });
    const { findByTestId } = render(BoardPage);
    await findByTestId("case-board");
    expect(drop({ id: "open", column: "Open" })).toBe(false);
    expect(puts).toEqual([]);

    // Dragged on and straight back, before the reload: that is a change.
    expect(drop({ id: "open", column: "Pending" })).toBe(true);
    expect(drop({ id: "open", column: "Open" })).toBe(true);
    await waitFor(() =>
      expect(puts).toEqual([
        { pid: "open", status: "Pending" },
        { pid: "open", status: "Open" },
      ]),
    );
  });
});
