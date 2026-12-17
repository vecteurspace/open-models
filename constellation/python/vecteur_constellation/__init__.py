"""Store-and-forward constellation service model.

Which candidate fleet delivers every simulated vessel an update at the server within a promise,
and why not? One JSON-compatible scenario in, one JSON-compatible result out. The numerical core
is Rust (``vecteur_constellation._core``) and owns every check; this layer refuses only values
JSON cannot carry exactly, passes canonical JSON text to the core and raises ``ScenarioError``
for an invalid scenario.

>>> import vecteur_constellation as vc
>>> result = vc.simulate(vc.example("queue_probe"))
>>> result["status"], result["max_gap_min"], result["verdict"]
('computed', 30.0, 'fails')
"""

from __future__ import annotations

import json
import math
from typing import Any

from . import _core

__all__ = ["ScenarioError", "__version__", "canonical_json", "example", "example_names", "simulate", "simulate_json"]

__version__: str = _core.core_version()


class ScenarioError(ValueError):
    """An invalid scenario, raised before any computation.

    ``errors`` lists ``{"code", "path", "message"}`` entries; ``code`` is one of ``invalid_json``,
    ``schema``, ``range`` or ``inconsistent``. ``code``, ``path`` and ``message`` repeat the
    first entry. A valid scenario outside the tested envelope is not an error: ``simulate``
    returns it with status ``unsupported``.
    """

    def __init__(self, errors: list[dict[str, str]]) -> None:
        self.errors = [{"code": e["code"], "path": e["path"], "message": e["message"]} for e in errors]
        first = self.errors[0]
        self.code, self.path, self.message = first["code"], first["path"], first["message"]
        super().__init__("; ".join(f"{e['code']} at {e['path'] or '<root>'}: {e['message']}" for e in self.errors))


def _error(code: str, path: str, message: str) -> ScenarioError:
    return ScenarioError([{"code": code, "path": path, "message": message}])


def _strict(value: Any, path: str) -> None:
    """Refuses what JSON cannot carry exactly: tuples, sets, non-string keys, NaN, infinities."""
    if value is None or isinstance(value, (bool, str, int)):
        return
    if isinstance(value, float):
        if not math.isfinite(value):
            raise _error("schema", path, "NaN and infinities are not JSON numbers")
        return
    if isinstance(value, list):
        for i, item in enumerate(value):
            _strict(item, f"{path}[{i}]")
        return
    if isinstance(value, dict):
        for key, item in value.items():
            if not isinstance(key, str):
                raise _error("schema", path, f"object keys must be strings, got {type(key).__name__}")
            _strict(item, f"{path}.{key}" if path else key)
        return
    raise _error("schema", path, f"{type(value).__name__} is not a JSON value (use dict, list, str, int, float, bool or None)")


def canonical_json(scenario: dict) -> str:
    """The exact text ``simulate`` passes to the core: sorted keys, compact separators, UTF-8.

    ``result["input_sha256"]`` is the SHA-256 of this text encoded as UTF-8.
    """
    if not isinstance(scenario, dict):
        raise _error("schema", "", f"a scenario is a dict, got {type(scenario).__name__}")
    _strict(scenario, "")
    return json.dumps(scenario, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False)


def simulate(scenario: dict) -> dict:
    """Runs a scenario dict and returns the result dict (JSON-compatible).

    ``result["status"]`` is ``computed``, or ``unsupported`` for a valid scenario outside the
    tested envelope (``result["unsupported"]`` names each failed check; no outputs). Every key
    is required; optional values take an explicit ``None``. Raises ``ScenarioError`` for an
    invalid scenario and ``RuntimeError`` for an internal fault, which is a defect.
    """
    ok, payload = _core.run(canonical_json(scenario))
    data = json.loads(payload)
    if not ok:
        raise ScenarioError(data["errors"])
    return data


def _no_duplicates(pairs: list[tuple[str, Any]]) -> dict:
    out: dict = {}
    for key, value in pairs:
        if key in out:
            raise _error("invalid_json", "", f"duplicate key `{key}`")
        out[key] = value
    return out


def _no_constant(name: str) -> Any:
    raise _error("invalid_json", "", f"{name} is not a JSON number")


def simulate_json(text: str) -> dict:
    """Runs a scenario given as JSON text; duplicate keys, NaN and infinities are refused."""
    if not isinstance(text, str):
        raise _error("schema", "", "scenario text must be a str")
    try:
        scenario = json.loads(text, object_pairs_hook=_no_duplicates, parse_constant=_no_constant)
    except json.JSONDecodeError as error:
        raise _error("invalid_json", "", str(error)) from None
    return simulate(scenario)


def example_names() -> list[str]:
    """Names of the bundled example scenarios; the first is the default."""
    return list(_core.example_names())


def example(name: str | None = None) -> dict:
    """A bundled example scenario as a fresh dict (default: the flagship ``fleet_service``)."""
    chosen = example_names()[0] if name is None else name
    text = _core.example(chosen)
    if text is None:
        raise ValueError(f"unknown example `{chosen}`; choose one of {', '.join(example_names())}")
    return json.loads(text)
