"""Regression tests for the format-specifier rules in i18n-check.py.

Run with: python3 -m unittest discover -s src/scripts -p 'test_*.py'
"""

import importlib.util
import unittest
from pathlib import Path

_SPEC = importlib.util.spec_from_file_location(
    "i18n_check", Path(__file__).resolve().parent / "i18n-check.py"
)
i18n_check = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(i18n_check)


class FormatSpecifierTests(unittest.TestCase):
    def test_positional_string_and_integer_specifiers(self):
        self.assertEqual(i18n_check.args("%1$s and %2$d"), {"%1$s", "%2$d"})

    def test_precision_width_and_hex_are_arguments(self):
        # Before the fix these were invisible, so a translation could drop or
        # change them without the check noticing.
        self.assertEqual(i18n_check.args("%1$.2f"), {"%1$.2f"})
        self.assertEqual(i18n_check.args("%2$05d"), {"%2$05d"})
        self.assertEqual(i18n_check.args("%1$x"), {"%1$x"})

    def test_literal_percent_is_not_an_argument(self):
        self.assertEqual(i18n_check.args("100%% of %1$05d"), {"%1$05d"})
        self.assertEqual(i18n_check.args("%s and %%s"), {"%s"})

    def test_plain_text_has_no_arguments(self):
        self.assertEqual(i18n_check.args("plain text"), set())


if __name__ == "__main__":
    unittest.main()
