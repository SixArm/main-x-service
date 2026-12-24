<script lang="ts">
    import type { ActionData } from "./$types";
    import { enhance } from "$app/forms";
    import { i18n, t } from "#lib/i18n.svelte.js";
    import {
        PUBLIC_MAGIC_LINK_SIGNIN_ENABLED,
        PUBLIC_OIDC_SIGNIN_ENABLED,
    } from "$app/env/public";
    import { magicLinkEnabled } from "#lib/magic-link.js";

    let { form }: { form: ActionData } = $props();
    // Opt-in federated sign-in (EV-2): a plain <a> BROWSER NAVIGATION to
    // /signin/sso, not a form action or fetch. Magic link stays default.
    const ssoEnabled = PUBLIC_OIDC_SIGNIN_ENABLED === "true";
    const emailEnabled = magicLinkEnabled(PUBLIC_MAGIC_LINK_SIGNIN_ENABLED);
</script>

<!--
  Sign-in page (BFF, per-app magic-link login). Posts to the `default`
  server action, which calls the authentication service server-side with a
  return URL pointing back at THIS app's /verify. No token is held in the
  browser. (Copy uses plain English; full i18n for the signin/verify pages
  is a follow-up — the entity apps had no login UI before the BFF.)
-->
<svelte:head><title>Sign in</title></svelte:head>

<h1>Sign in</h1>

{#if form?.sent}
    <p class="banner">Check your email for a sign-in link.</p>
{:else}
    {#if emailEnabled}
        <form class="stack" method="POST" {@attach enhance()}>
            <label>
                Email
                <input
                    type="email"
                    name="email"
                    required
                    autocomplete="email"
                />
            </label>
            <input type="hidden" name="locale" value={i18n.locale} />
            <button class="button" type="submit">Send magic link</button>
            {#if form?.error}
                <p class="banner" role="alert">
                    Could not send the sign-in link. Please try again.
                </p>
            {/if}
        </form>
    {/if}
    {#if ssoEnabled}
        <p>
            <a class="button" href="/signin/sso">{t("signin.sso")}</a>
        </p>
    {/if}
{/if}
