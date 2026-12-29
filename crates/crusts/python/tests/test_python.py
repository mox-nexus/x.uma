"""What only the Python package can get wrong: Python values in and out."""

import json
import math
import threading

import pytest

import xuma


def rule(name, input_config, match):
    return {
        "predicate": {
            "singlePredicate": {
                "input": {"name": name, "typedConfig": input_config},
                **match,
            }
        },
        "onMatch": {
            "action": {
                "name": name,
                "typedConfig": {
                    "@type": "type.googleapis.com/xuma.core.v1.NamedAction",
                    "name": name,
                    "metadata": {"team": "core"},
                },
            }
        },
    }


def key(name, **fields):
    return {"@type": "type.googleapis.com/xuma.core.v1.MapInput", "key": name, **fields}


def matcher(*rules):
    return xuma.Matcher.from_config("kv", json.dumps({"matcherList": {"matchers": rules}}))


ADMIN = matcher(rule("role", key("role"), {"valueMatch": {"exact": "admin"}}))


def int_rule(**comparison):
    typed = {"@type": "type.googleapis.com/xuma.core.v1.Int64Matcher", **comparison}
    return rule("n", key("n", type="int"), {"customMatch": {"name": "n", "typedConfig": typed}})


def test_a_bool_is_not_read_as_the_integer_it_subclasses():
    one = matcher(int_rule(exact="1"))
    assert one.match({"n": 1}).kind == "action"
    assert one.match({"n": True}).kind == "no_match"


def test_integers_keep_every_bit():
    big = matcher(int_rule(exact=str(2**63 - 1)))
    assert big.match({"n": 2**63 - 1}).kind == "action"
    assert big.match({"n": 2**63 - 2}).kind == "no_match"
    assert big.match({"n": 2**63}).kind == "no_match"
    assert big.match({"n": 2**80}).kind == "no_match"


def test_a_tuple_reads_as_a_list():
    config = json.dumps(
        {
            "matcherList": {
                "matchers": [
                    rule(
                        "accept",
                        {
                            "@type": "type.googleapis.com/xuma.http.v1.HeaderInput",
                            "name": "accept",
                        },
                        {"valueMatch": {"exact": "a,b"}},
                    )
                ]
            }
        }
    )
    http = xuma.Matcher.from_config("http", config)
    assert http.match({"headers": {"accept": ("a", "b")}}).kind == "action"


@pytest.mark.parametrize(
    "value, kind",
    [(object(), "object"), (b"admin", "bytes"), (math.nan, "float"), (math.inf, "float"), (10**400, "int")],
    ids=["object", "bytes", "nan", "inf", "huge"],
)
def test_a_value_with_no_json_form_is_named_by_its_type(value, kind):
    with pytest.raises(xuma.ContextError) as raised:
        ADMIN.match({"role": value})
    assert raised.value.metadata == {"type": kind}


def test_a_key_that_is_not_text_is_refused():
    with pytest.raises(xuma.ContextError):
        ADMIN.match({1: "admin"})


def test_a_lone_surrogate_is_refused():
    with pytest.raises(xuma.ContextError):
        ADMIN.match({"role": "\ud800"})


def test_a_context_that_holds_itself_is_refused():
    loop = {}
    loop["role"] = loop
    with pytest.raises(xuma.ContextError) as raised:
        ADMIN.match(loop)
    assert raised.value.metadata == {"max": 128}


def test_a_caller_cannot_change_what_the_next_one_reads():
    first = ADMIN.match({"role": "admin"}).action
    first.config["metadata"]["team"] = "changed"
    assert ADMIN.match({"role": "admin"}).action.config["metadata"] == {"team": "core"}


def test_errors_are_value_errors():
    assert issubclass(xuma.LoadError, ValueError)
    assert issubclass(xuma.ContextError, ValueError)


def test_text_that_is_not_json_is_a_load_error():
    with pytest.raises(xuma.LoadError) as raised:
        xuma.Matcher.from_config("kv", "not json")
    assert raised.value.reason == "DOCUMENT_INVALID"


def test_one_matcher_serves_many_threads():
    wrong = []

    def work():
        for _ in range(500):
            if ADMIN.match({"role": "admin"}).kind != "action":
                wrong.append(1)

    threads = [threading.Thread(target=work) for _ in range(8)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert not wrong


def test_a_result_prints_as_what_it_is():
    assert repr(ADMIN.match({})) == (
        'ActionMatchResult(kind="no_match", action=None, fallback=False)'
    )
    assert "role" in repr(ADMIN.match({"role": "admin"}))
