"""Standalone HTML review of a scenario and its lever presets.

Every number in the page comes from ``simulate``: the scenario as given, and the same scenario
with one lever moved at a time (duty cycle, array power, handover order, arrival deadline,
electric load, all-electric, all-chemical, separation date). The page has no network dependency: data, styles and
scripts are inline. Open ``review.html#selftest`` to run its own rendering checks.
"""

from __future__ import annotations

import copy
import datetime as dt
import json
from importlib import resources
from pathlib import Path
from typing import Any, Callable

from . import ScenarioError, __version__, simulate

MAX_HISTORY_ROWS = 400
Edit = Callable[[dict[str, Any]], bool]


def _scale(path: tuple[str, ...], factor: float, digits: int) -> Edit:
    def edit(s: dict[str, Any]) -> bool:
        node = s
        for key in path[:-1]:
            node = node[key]
        node[path[-1]] = round(node[path[-1]] * factor, digits)
        return True

    return edit


def _reverse_order(s: dict[str, Any]) -> bool:
    service = s.get("service")
    if not service or len(service["order"]) < 2:
        return False
    service["order"] = list(reversed(service["order"]))
    return True


def _all_electric(s: dict[str, Any]) -> bool:
    o, c = s["initial_orbit"], s["chemical_phase"]
    if c["burns"] == 0:
        return False
    c.update(target_perigee_altitude_km=o["perigee_altitude_km"], target_inclination_deg=o["inclination_deg"], burns=0)
    return True


def _all_chemical(s: dict[str, Any]) -> bool:
    o, c = s["initial_orbit"], s["chemical_phase"]
    c.update(target_perigee_altitude_km=o["apogee_altitude_km"], target_inclination_deg=0.0, burns=max(c["burns"], 1))
    return True


def _shift(path: tuple[str, ...], delta: float) -> Edit:
    def edit(s: dict[str, Any]) -> bool:
        node = s
        for key in path[:-1]:
            node = node[key]
        if node[path[-1]] + delta <= 0:
            return False
        node[path[-1]] = round(node[path[-1]] + delta, 6)
        return True

    return edit


def _later_separation(s: dict[str, Any]) -> bool:
    t = dt.datetime.strptime(s["epoch_utc"], "%Y-%m-%dT%H:%M:%SZ")
    month = t.month + 4
    year, month = t.year + (month - 1) // 12, (month - 1) % 12 + 1
    s["epoch_utc"] = t.replace(year=year, month=month, day=min(t.day, 28)).strftime("%Y-%m-%dT%H:%M:%SZ")
    return True


# (id, button label, what changes, edit). Each edit moves one lever of the given scenario.
LEVERS: list[tuple[str, str, str, Edit]] = [
    ("duty_80", "Duty x 0.8", "Electric duty cycle multiplied by 0.8 (thrusting interrupted more often).",
     _scale(("electric_propulsion", "duty_cycle"), 0.8, 4)),
    ("duty_70", "Duty x 0.7", "Electric duty cycle multiplied by 0.7.", _scale(("electric_propulsion", "duty_cycle"), 0.7, 4)),
    ("array_93", "Array x 0.93", "Array power at separation multiplied by 0.93 (power-limited thrusters).",
     _scale(("electric_propulsion", "array_power_bol_w"), 0.93, 1)),
    ("order_reversed", "Order reversed", "Contracted handover order reversed.", _reverse_order),
    ("deadline_minus_30", "Deadline -30 d", "Arrival deadline 30 days earlier (inside the model-error allowance: the verdict may be open).",
     _shift(("requirements", "arrival_deadline_day"), -30.0)),
    ("electric_load_82", "Electric load x 0.82", "Electric propellant loaded multiplied by 0.82 (transfer, relocation and reserve compete).",
     _scale(("spacecraft", "electric_propellant_loaded_kg"), 0.82, 1)),
    ("all_electric", "All electric", "No chemical burns: the electric phase starts from the separation orbit.", _all_electric),
    ("all_chemical", "All chemical", "Chemical burns circularise at the apogee radius and remove the inclination.", _all_chemical),
    ("later_separation", "Separation +4 months", "Separation four months later (eclipse geometry and Sun distance change).",
     _later_separation),
]


def presets(base: dict[str, Any]) -> list[dict[str, Any]]:
    """The scenario as given and every applicable one-lever variant."""
    out = [{"id": "baseline", "label": "Plan as given", "lever": "The scenario as written.", "scenario": copy.deepcopy(base)}]
    for pid, label, lever, edit in LEVERS:
        scenario = copy.deepcopy(base)
        if edit(scenario):
            out.append({"id": pid, "label": label, "lever": lever, "scenario": scenario})
    return out


def _thin_history(history: dict[str, list[Any]]) -> dict[str, list[Any]]:
    n = len(history["day"])
    if n <= MAX_HISTORY_ROWS:
        return history
    stride = -(-n // MAX_HISTORY_ROWS)
    keep = [j for j in range(n) if history["phase"][j] == "chemical" or j % stride == 0 or j == n - 1]
    return {k: [v[j] for j in keep] for k, v in history.items()}


def review_data(base: dict[str, Any]) -> dict[str, Any]:
    """Run every preset through the engine and collect what the page shows."""
    runs = []
    for p in presets(base):
        try:
            result = simulate(p["scenario"])
        except ScenarioError as err:
            if p["id"] == "baseline":
                raise
            result = {"status": "invalid", "errors": err.errors}
        if result.get("history"):
            result["history"] = _thin_history(result["history"])
        runs.append({k: p[k] for k in ("id", "label", "lever")} | {"scenario": p["scenario"], "result": result})
    return {
        "package_version": __version__,
        "generated_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "presets": runs,
    }


def render(data: dict[str, Any]) -> str:
    """The standalone page for ``review_data`` output."""
    template = resources.files(__package__).joinpath("data/review_template.html").read_text(encoding="utf-8")
    payload = json.dumps(data, allow_nan=False, ensure_ascii=True).replace("</", "<\\/")
    if template.count("__REVIEW_DATA__") != 1:
        raise RuntimeError("review template must hold exactly one data placeholder")
    return template.replace("__REVIEW_DATA__", payload)


def write_report(scenario: dict[str, Any], out: Path) -> str:
    """Write the review page for ``scenario`` to ``out``; returns the plan's result status."""
    data = review_data(scenario)
    out.write_text(render(data), encoding="utf-8")
    return str(data["presets"][0]["result"]["status"])
