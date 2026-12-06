"""Unit tests for the parts of auth-smoke-test.py that need no services."""

import importlib.util
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "auth_smoke_test", Path(__file__).with_name("auth-smoke-test.py"))
SMOKE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SMOKE)

LINE = ("INFO magic link issued (dev: open the link) \x1b[3memail\x1b[0m=%s locale=en "
        "magic_link=http://localhost:5173/verify?token=%s method=POST")


class AuthSmokeHelpers(unittest.TestCase):
    def test_newest_token_for_that_address_only(self):
        log = "\n".join([LINE % ("a@example.test", "old"), LINE % ("b@example.test", "theirs"),
                         LINE % ("a@example.test", "new_-1")])
        self.assertEqual(SMOKE.magic_link_token(log, "a@example.test"), "new_-1")
        self.assertIsNone(SMOKE.magic_link_token(log, "c@example.test"))

    def test_tamper_changes_only_the_payload(self):
        token = "v4.public.AAAAAAAA.footer"
        changed = SMOKE.tamper(token)
        self.assertNotEqual(changed, token)
        self.assertEqual(len(changed), len(token))
        self.assertEqual(changed.split(".")[3], "footer")


if __name__ == "__main__":
    unittest.main()
