// Kiosk (wall touchscreen) render of the same board, chrome-less.
// Always masked: the display is in a corridor, so redaction is not something
// its address can switch off. The service also masks a kiosk device identity
// on its own (spec `auth.md`, "Kiosk devices").

import type { PageLoad } from "./$types";
import { getWhiteboard } from "#lib/api/flow.js";

export const load: PageLoad = async ({ fetch, params }) => {
  const board = await getWhiteboard(params.pid, fetch, true);
  return { board, masked: true };
};
