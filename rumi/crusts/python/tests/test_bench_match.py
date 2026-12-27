"""The cost of loading a config and matching a context, per domain (D-066).

The configs and contexts are the shared ones in `spec/tests/08_client`, so a
row here and the row of the same name in `bench/match.bench.ts` measure the
same work.

Run `just bench-xuma-py`; a debug build inverts every verdict drawn from this.
"""

import json
from pathlib import Path

import pytest

from xuma import Matcher

SURFACE = json.loads(
    (Path(__file__).parents[4] / "spec/tests/08_client/surface.json").read_text()
)
ENTRIES = {entry["domain"]: entry for entry in reversed(SURFACE["loads"])}
BROWSER = {f"x-header-{i}": "a value of ordinary length" for i in range(12)}


def load(domain):
    return Matcher.from_config(domain, json.dumps(ENTRIES[domain]["config"]))


def context(domain):
    return ENTRIES[domain]["cases"][0]["context"]


@pytest.mark.parametrize("domain", ENTRIES)
def test_bench_load(benchmark, domain):
    benchmark(Matcher.from_config, domain, json.dumps(ENTRIES[domain]["config"]))


@pytest.mark.parametrize("domain", ENTRIES)
def test_bench_match(benchmark, domain):
    benchmark(load(domain).match, context(domain))


@pytest.mark.parametrize("domain", ENTRIES)
def test_bench_trace(benchmark, domain):
    benchmark(load(domain).trace, context(domain))


def test_bench_match_many_headers(benchmark):
    request = context("http")
    benchmark(load("http").match, {"headers": BROWSER | request["headers"]})
