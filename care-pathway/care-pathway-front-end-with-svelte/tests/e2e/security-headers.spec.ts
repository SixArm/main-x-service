// Every page is served with a content security policy and frame protection,
// and the app runs under that policy without breaking it (AUD-M4).

import { expect, test } from "@playwright/test";

test("pages are served and run under the security headers", async ({
  page,
}) => {
  const violations: string[] = [];
  await page.exposeFunction("cspViolation", (v: string) => violations.push(v));
  await page.addInitScript(() =>
    document.addEventListener("securitypolicyviolation", (e) =>
      (window as unknown as { cspViolation(v: string): void }).cspViolation(
        `${e.violatedDirective} ${e.blockedURI}`,
      ),
    ),
  );

  const response = await page.goto("/tour");
  const headers = response!.headers();
  const policy = headers["content-security-policy"];
  for (const directive of [
    "default-src 'self'",
    "object-src 'none'",
    "base-uri 'self'",
    "frame-ancestors 'none'",
  ]) {
    expect(policy).toContain(directive);
  }
  expect(policy).toMatch(/script-src 'self' 'nonce-/);
  expect(headers["x-frame-options"]).toBe("DENY");
  expect(headers["x-content-type-options"]).toBe("nosniff");
  expect(headers["referrer-policy"]).toBe("same-origin");

  // Rendered by the client, so the app's own scripts were allowed to run.
  await expect(page.locator("h1").first()).toBeVisible();
  await page.waitForLoadState("networkidle");
  expect(violations).toEqual([]);
});
