"""Match a context against rules written as an xDS `Matcher`.

    matcher = Matcher.from_config("http", config)
    found = matcher.match({"headers": {":method": "GET", ":path": "/api"}})
    if found.kind == "action":
        print(found.action.name)
"""

from typing import Any, Literal, final

__all__ = [
    "Action",
    "ActionMatchResult",
    "ContextError",
    "LoadError",
    "Matcher",
    "Trace",
    "TraceStep",
    "domains",
]

@final
class Matcher:
    """A loaded rule set. Immutable, and safe to share between threads."""

    @staticmethod
    def from_config(domain: str, config: str) -> Matcher:
        """Load a config: an `xds.type.matcher.v3.Matcher` as protojson text.

        `domain` is one of `domains()`. Raises `LoadError`.
        """

    def match(self, context: Any) -> ActionMatchResult:
        """Match one context, whose shape is the domain's:

        - `kv`: `{name: value}`, each value a string, number or boolean.
        - `http`: `{"headers": {name: value}}`, each value a string or a list
          of strings, with `:method`, `:path`, `:authority` and `:scheme`
          beside the request headers.
        - `agent`: `{"host": h, "event": e, "payload": {h: payload}}`.

        Raises `ContextError`.
        """

    def trace(self, context: Any) -> Trace:
        """Match one context and say what each rule did. Raises `ContextError`."""

@final
class ActionMatchResult:
    """How a match ended."""

    @property
    def kind(self) -> Literal["action", "no_match", "undecided"]:
        """Later versions may add a kind; treat one you do not know as not an action.

        `undecided` means a value the rules mark `required` was absent.
        """

    @property
    def action(self) -> Action | None:
        """The action, when `kind` is `"action"`."""

    @property
    def fallback(self) -> bool:
        """Whether the action came from an `onNoMatch`, at any level."""

@final
class Action:
    """The action a match ended in, as the config wrote it."""

    @property
    def index(self) -> int:
        """Its position among the config's actions."""

    @property
    def name(self) -> str:
        """The name of its `TypedExtensionConfig`, which two actions may share."""

    @property
    def type_url(self) -> str:
        """Its type, without the `type.googleapis.com/` prefix."""

    @property
    def config(self) -> dict[str, Any]:
        """Its fields in protojson. A field at its default value is left out."""

@final
class Trace:
    """A match and what each rule did on the way to it."""

    @property
    def result(self) -> ActionMatchResult:
        """What `match` returns for the same context."""

    @property
    def steps(self) -> list[TraceStep]:
        """One step per rule tried, in order.

        Where a tree tried one entry and it holds a matcher, these are that
        matcher's steps.
        """

@final
class TraceStep:
    """What one rule did."""

    @property
    def rule(self) -> int:
        """The rule's position in its list, or the attempt's in a tree."""

    @property
    def result(self) -> Literal["matched", "no_match", "undecided"]: ...
    @property
    def detail(self) -> str:
        """Text for a person. Its wording may change in any version."""

class LoadError(ValueError):
    """The config is wrong."""

    reason: str
    """What went wrong, to branch on: `UNKNOWN_DOMAIN`, `DOCUMENT_INVALID`,
    `UNKNOWN_TYPE_URL`, `INCOMPATIBLE_TYPES`, `INVALID_PATTERN`,
    `LIMIT_EXCEEDED`, `UNSUPPORTED`. Later versions may add more."""

    metadata: dict[str, Any]
    """The values the message mentions."""

class ContextError(ValueError):
    """The value passed to a match is not the domain's context."""

    reason: str
    """`CONTEXT_INVALID`."""

    metadata: dict[str, Any]
    """The values the message mentions."""

def domains() -> list[str]:
    """The domains this build has."""
