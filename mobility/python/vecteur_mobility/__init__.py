"""Hybrid chemical/electric GTO to GEO transfer with ordered customer handovers.

Public API (see API.md):

    example() -> dict            a fresh copy of the canonical example scenario
    simulate(scenario) -> dict   the result document, JSON-compatible
    ScenarioError                raised for invalid input; .errors lists {"code", "path", "message"}
    __version__                  package and engine version (one owner: the Cargo workspace)

Every input key is required, except force_model.sun_moon, which counts as false when it is
absent. Validation, physics and the result document live in the compiled Rust engine; this module
only converts between dict and JSON text, refusing values that JSON would silently reinterpret.
"""

from __future__ import annotations

import json
import math
from importlib import resources
from typing import Any

from . import _engine

__all__ = ["ScenarioError", "SCENARIO_SCHEMA", "RESULT_SCHEMA", "example", "simulate", "__version__"]

__version__: str = _engine.engine_version()

SCENARIO_SCHEMA = "vecteur.mobility.scenario/1"
RESULT_SCHEMA = "vecteur.mobility.result/2"


class ScenarioError(ValueError):
    """The scenario is not valid input. ``errors`` lists every problem with its stable ``code``,
    its JSON ``path`` and a ``message``."""

    def __init__(self, errors: list[dict[str, str]]):
        self.errors = errors
        shown = "; ".join(f"{e['path']}: {e['message']}" for e in errors[:5])
        more = f" (+{len(errors) - 5} more)" if len(errors) > 5 else ""
        super().__init__(f"invalid scenario: {shown}{more}")


def example() -> dict[str, Any]:
    """The canonical example scenario (synthetic, illustrative), as a fresh dict."""
    text = resources.files(__package__).joinpath("data/example_scenario.json").read_text(encoding="utf-8")
    return json.loads(text)


def _check_plain_json(value: Any, path: str, errors: list[dict[str, str]]) -> None:
    """Refuse values that json.dumps would coerce (tuples, non-string keys, NaN, numpy types)."""
    if value is None or isinstance(value, (bool, str)):
        return
    if isinstance(value, int):
        return
    if isinstance(value, float):
        if not math.isfinite(value):
            errors.append({"code": "not_finite", "path": path, "message": f"non-finite number {value!r}"})
        return
    if isinstance(value, list):
        for j, item in enumerate(value):
            _check_plain_json(item, f"{path}[{j}]", errors)
        return
    if isinstance(value, dict):
        for key, item in value.items():
            if not isinstance(key, str):
                errors.append({"code": "wrong_type", "path": path, "message": f"object key {key!r} is not a string"})
                continue
            _check_plain_json(item, key if path == "$" else f"{path}.{key}", errors)
        return
    errors.append({"code": "wrong_type", "path": path,
                   "message": f"unsupported type {type(value).__name__}; use dict, list, str, int, float, bool or None"})


def simulate_json(text: str) -> dict[str, Any]:
    """Run a scenario given as JSON text. Returns the result document for ``computed`` and
    ``unsupported``; raises ScenarioError for invalid input and RuntimeError for an engine fault."""
    doc = json.loads(_engine.simulate_json(text))
    status = doc.get("status")
    if status == "invalid":
        raise ScenarioError(doc["errors"])
    if status == "error":
        raise RuntimeError(f"engine fault (a bug, not an answer): {doc['errors']}")
    return doc


def simulate(scenario: dict[str, Any]) -> dict[str, Any]:
    """Run a scenario dict and return the result dict (see API.md for every key)."""
    if not isinstance(scenario, dict):
        raise ScenarioError([{"code": "wrong_type", "path": "$", "message": f"expected a dict, got {type(scenario).__name__}"}])
    errors: list[dict[str, str]] = []
    _check_plain_json(scenario, "$", errors)
    if errors:
        raise ScenarioError(errors)
    return simulate_json(json.dumps(scenario, allow_nan=False))
