// Whether this deployment offers magic-link sign-in.
//
// Mirrors the auth service's `AUTH_MAGIC_LINK_ENABLED`: an instance that
// accepts only enterprise SSO (spec/nhs-wales-supplier-assurance NWS-A3)
// sets PUBLIC_MAGIC_LINK_SIGNIN_ENABLED=false, so the email form is not
// offered — the auth service would answer 404 to it.
// Unset, empty, or anything but 'false' keeps today's behaviour: on.

/** True unless `value` is 'false' (any case, surrounding space ignored). */
export function magicLinkEnabled(value: string | undefined): boolean {
    return (value ?? '').trim().toLowerCase() !== 'false';
}
