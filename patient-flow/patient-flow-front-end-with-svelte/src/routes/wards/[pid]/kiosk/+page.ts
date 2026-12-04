// Kiosk (wall touchscreen) render of the same board, chrome-less.
// `?masked=1` enforces server-side corridor redaction on both the initial
// load and subsequent ETag polls (combinable monotonically with server-side
// ABAC `mask` — spec `auth.md`).

import type { PageLoad } from "./$types";
import { getWhiteboard } from "#lib/api/flow.js";

export const load: PageLoad = async ({ fetch, params, url }) => {
  const masked = url.searchParams.get("masked") === "1";
  const board = await getWhiteboard(params.pid, fetch, masked);
  return { board, masked };
};
