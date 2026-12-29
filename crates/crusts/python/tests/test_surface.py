"""The client surface (D-070): the cases every implementation shares."""

import json
from pathlib import Path

import pytest

import xuma

SURFACE = json.loads(
    (Path(__file__).parents[4] / "spec/tests/08_client/surface.json").read_text()
)
LOADS = SURFACE["loads"]
REFUSED = SURFACE["refused"]


def by_name(entries):
    return pytest.mark.parametrize("entry", entries, ids=[e["name"] for e in entries])


def as_json(found):
    action = found.action
    return {
        "kind": found.kind,
        "action": action
        and {
            "index": action.index,
            "name": action.name,
            "type_url": action.type_url,
            "config": action.config,
        },
        "fallback": found.fallback,
    }


def test_every_domain_has_cases():
    assert set(xuma.domains()) == {entry["domain"] for entry in LOADS}


@by_name(LOADS)
def test_a_match_and_its_trace_give_the_stated_result(entry):
    matcher = xuma.Matcher.from_config(entry["domain"], json.dumps(entry["config"]))
    assert entry["cases"]
    for case in entry["cases"]:
        assert as_json(matcher.match(case["context"])) == case["result"]
        trace = matcher.trace(case["context"])
        assert as_json(trace.result) == case["result"]
        assert [[s.rule, s.result] for s in trace.steps] == case["steps"]


@by_name(LOADS)
def test_a_value_that_is_not_the_context_is_refused(entry):
    matcher = xuma.Matcher.from_config(entry["domain"], json.dumps(entry["config"]))
    for bad in entry["bad_contexts"]:
        for read in (matcher.match, matcher.trace):
            with pytest.raises(xuma.ContextError) as raised:
                read(bad["context"])
            assert raised.value.reason == "CONTEXT_INVALID"
            assert bad["metadata"].items() <= raised.value.metadata.items()


@by_name(REFUSED)
def test_a_config_that_does_not_load_says_why(entry):
    with pytest.raises(xuma.LoadError) as raised:
        xuma.Matcher.from_config(entry["domain"], json.dumps(entry["config"]))
    assert raised.value.reason == entry["reason"]
    assert entry["metadata"].items() <= raised.value.metadata.items()
