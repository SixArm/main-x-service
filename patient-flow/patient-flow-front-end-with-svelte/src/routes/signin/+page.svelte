<script lang="ts">
  import type { ActionData } from "./$types";
  import { enhance } from "$app/forms";
  import { PUBLIC_MAGIC_LINK_SIGNIN_ENABLED, PUBLIC_OIDC_SIGNIN_ENABLED } from '$app/env/public';
  import { magicLinkEnabled } from "#lib/magic-link.js";
  import { t } from "#lib/i18n.svelte.js";

  let { form }: { form: ActionData } = $props();
  // Opt-in SSO (EV-2): a plain <a> browser navigation to /signin/sso,
  // not a form action or fetch. Magic link stays the default.
  const ssoEnabled = PUBLIC_OIDC_SIGNIN_ENABLED === "true";
  const emailEnabled = magicLinkEnabled(PUBLIC_MAGIC_LINK_SIGNIN_ENABLED);
</script>

<!--
  Sign-in page (BFF, per-app magic-link login, PF-T18). Posts to the
  `default` server action, which calls the authentication service
  server-side with a return URL pointing back at THIS app's /verify.
  No token is held in the browser.
-->
<svelte:head><title>Sign in — Patient Flow</title></svelte:head>

<h1>Sign in</h1>

{#if form?.sent}
  <div class="panel">
    <p>Check your email for a sign-in link.</p>
  </div>
{:else}
  <div class="panel">
    {#if emailEnabled}
      <form class="row" method="POST" {@attach enhance()}>
        <label>
          Email
          <input type="email" name="email" required autocomplete="email" />
        </label>
        <button class="primary" type="submit">Send magic link</button>
      </form>
      {#if form?.error}
        <p class="error" role="alert">
          Could not send the sign-in link. Please try again.
        </p>
      {/if}
    {/if}
    {#if ssoEnabled}
      <p>
        <a class="btn" href="/signin/sso">{t("signin.sso")}</a>
      </p>
    {/if}
  </div>
{/if}
