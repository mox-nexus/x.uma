"""The canonical config suite, `spec/tests/07_protojson/`."""

import json
from pathlib import Path

import pytest
import yaml

import xuma

FIXTURES = [
    fixture
    for path in sorted((Path(__file__).parents[4] / "spec/tests/07_protojson").glob("*.yaml"))
    for fixture in yaml.safe_load_all(path.read_text())
]


def load(fixture):
    return xuma.Matcher.from_config(
        fixture.get("domain", "kv"), json.dumps(fixture["proto_matcher"])
    )


def context(fixture, case):
    if fixture.get("domain", "kv") == "kv":
        return case.get("context", {})
    request = case["http_request"]
    pseudo = {":method": request.get("method"), ":path": request.get("path")}
    headers = {name: value for name, value in pseudo.items() if value}
    return {"headers": headers | request.get("headers", {})}


def test_the_suite_is_there():
    assert len(FIXTURES) > 50


@pytest.mark.parametrize("fixture", FIXTURES, ids=[f["name"] for f in FIXTURES])
def test_fixture(fixture):
    # A fixture that does not list this binding must not load here, so an
    # exception that has stopped being one is caught.
    if "python" not in fixture["implementations"]:
        with pytest.raises(xuma.LoadError):
            load(fixture)
        return
    if fixture.get("expect_error"):
        with pytest.raises(xuma.LoadError) as raised:
            load(fixture)
        assert fixture.get("error_contains", "") in str(raised.value)
        return
    matcher = load(fixture)
    assert fixture["cases"]
    for case in fixture["cases"]:
        found = matcher.match(context(fixture, case))
        name = found.action and found.action.config["name"]
        undecided = found.kind == "undecided"
        assert (name, undecided) == (case["expect"], case.get("expect_undecided", False)), case["name"]
