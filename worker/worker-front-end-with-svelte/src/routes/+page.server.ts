// Sign-out action (BFF): revoke the session server-side, then clear the
// httpOnly cookie and redirect home.

import type { Actions, PageServerLoad } from "./$types";
import { redirect } from "@sveltejs/kit";
import { signout } from "#lib/server/auth.js";
import { CSRF_COOKIE, SESSION_COOKIE } from "#lib/server/session.js";

// `page.data.title` convention (see `../+layout.svelte`): mirrors this
// route's own <svelte:head><title> so SharePicker gets the right title
// without reading the DOM.
// Signed out the page is the splash; signed in it is the dashboard.
export const load: PageServerLoad = ({ locals }) => {
  return {
    title:
      locals.sessionId !== null
        ? "Dashboard · Worker Service"
        : "Worker Service · Main X Index",
  };
};

export const actions: Actions = {
  signout: async ({ locals, fetch, cookies }) => {
    if (locals.sessionId) {
      // Sign out here even when the authentication service cannot be reached.
      // Log only the error's name: its message can quote a header we sent.
      try {
        await signout(fetch, locals.sessionId, cookies.get(CSRF_COOKIE));
      } catch (err) {
        console.error(
          "sign-out: the session was not revoked upstream:",
          err instanceof Error ? err.name : "unknown error",
        );
      }
    }
    cookies.delete(SESSION_COOKIE, { path: "/" });
    cookies.delete(CSRF_COOKIE, { path: "/" });
    redirect(303, "/");
  },
};
