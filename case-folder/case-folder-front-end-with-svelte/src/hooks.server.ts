// Set the security headers on every server response (AUD-M4).

import type { Handle } from '@sveltejs/kit/hooks';
import { withSecurityHeaders } from '#lib/security-headers.js';

export const handle: Handle = async ({ event, resolve }) =>
    withSecurityHeaders(await resolve(event));
