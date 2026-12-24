// Audit trail: recent entries, plus the ward-scoped handover query
// (?ward=<pid>&since=<rfc3339>). Recent entries cover every ward, so the
// service refuses them (403) to a caller scoped to some wards; the page
// then still offers the handover query, which such a caller may use.

import type { PageLoad } from "./$types";
import { ApiError } from "#lib/api/client.js";
import { getHandover, getRecentAudits, getWards } from "#lib/api/flow.js";

export const load: PageLoad = async ({ fetch, url }) => {
  const ward = url.searchParams.get("ward");
  const since = url.searchParams.get("since");
  const wards = await getWards(fetch);
  if (ward && since) {
    const entries = await getHandover(ward, since, fetch);
    return { entries, wards, ward, since, recentRefused: false };
  }
  try {
    const entries = await getRecentAudits(fetch);
    return { entries, wards, ward, since, recentRefused: false };
  } catch (err) {
    if (!(err instanceof ApiError) || err.status !== 403) throw err;
    return { entries: [], wards, ward, since, recentRefused: true };
  }
};
