"""Tests of the build hook, `hook.py`; `-k TEXT` runs the cases whose name has TEXT."""

import unittest

import hook_test_all
import hook_test_base
import hook_test_check
import hook_test_copy
import hook_test_merge
import hook_test_python
import hook_test_results
import hook_test_signals
import hook_test_start
import hook_test_stop
import hook_test_tool
import hook_test_unneeded

# Importing a module registers its cases.
MODULES = (
    hook_test_all,
    hook_test_check,
    hook_test_copy,
    hook_test_merge,
    hook_test_python,
    hook_test_results,
    hook_test_signals,
    hook_test_start,
    hook_test_stop,
    hook_test_tool,
    hook_test_unneeded,
)


def load_tests(
    loader: unittest.TestLoader,
    _tests: unittest.TestSuite,
    _pattern: str | None,
) -> unittest.TestSuite:
    """Return the registered cases, as unittest asks for them."""
    return hook_test_base.suite(loader.testNamePatterns)
