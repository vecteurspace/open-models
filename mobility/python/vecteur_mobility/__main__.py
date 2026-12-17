"""Command line: ``python -m vecteur_mobility {example|run|report}``.

Exit codes: 0 result printed (whatever the verdict), 1 usage error or engine fault (message on
stderr), 2 invalid input (JSON ``{"status": "invalid", "errors": [...]}`` on stdout), 3 result
status ``unsupported``.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from . import ScenarioError, __version__, example, simulate_json

EXIT_OK, EXIT_USAGE_OR_FAULT, EXIT_INVALID, EXIT_UNSUPPORTED = 0, 1, 2, 3


def _dump(doc: object, pretty: bool) -> str:
    return json.dumps(doc, indent=2 if pretty else None, allow_nan=False)


def _read(path: str) -> str:
    return sys.stdin.read() if path == "-" else Path(path).read_text(encoding="utf-8")


def _run(text: str, pretty: bool) -> int:
    try:
        doc = simulate_json(text)
    except ScenarioError as err:
        print(_dump({"status": "invalid", "errors": err.errors}, pretty))
        return EXIT_INVALID
    except RuntimeError as err:  # an engine fault is a defect, never an answer
        print(f"vecteur_mobility: {err}", file=sys.stderr)
        return EXIT_USAGE_OR_FAULT
    print(_dump(doc, pretty))
    return EXIT_UNSUPPORTED if doc["status"] == "unsupported" else EXIT_OK


def _loads_strict(text: str) -> object:
    """json.loads that refuses duplicate keys and NaN/Infinity instead of keeping the last one."""

    def pairs(items: list[tuple[str, object]]) -> dict[str, object]:
        out: dict[str, object] = {}
        for key, value in items:
            if key in out:
                raise ValueError(f"duplicate key {key!r}")
            out[key] = value
        return out

    def constant(name: str) -> object:
        raise ValueError(f"non-finite number {name}")

    return json.loads(text, object_pairs_hook=pairs, parse_constant=constant)


def _report(text: str, out: Path) -> int:
    from .report import write_report

    try:
        scenario = _loads_strict(text)
    except ValueError as err:
        print(_dump({"status": "invalid", "errors": [{"code": "invalid_json", "path": "$", "message": f"not valid JSON: {err}"}]}, False))
        return EXIT_INVALID
    if not isinstance(scenario, dict):
        print(_dump({"status": "invalid", "errors": [{"code": "wrong_type", "path": "$", "message": "expected a JSON object"}]}, False))
        return EXIT_INVALID
    try:
        status = write_report(scenario, out)
    except ScenarioError as err:
        print(_dump({"status": "invalid", "errors": err.errors}, False))
        return EXIT_INVALID
    except RuntimeError as err:
        print(f"vecteur_mobility: {err}", file=sys.stderr)
        return EXIT_USAGE_OR_FAULT
    print(json.dumps({"status": status, "report": str(out.resolve())}))
    return EXIT_UNSUPPORTED if status == "unsupported" else EXIT_OK


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="python -m vecteur_mobility", description=__doc__.splitlines()[0])
    parser.add_argument("--version", action="version", version=f"vecteur_mobility {__version__}")
    sub = parser.add_subparsers(dest="command", required=True)
    p_ex = sub.add_parser("example", help="print the canonical example scenario JSON")
    p_ex.add_argument("--pretty", action="store_true", help="indent the JSON")
    p_run = sub.add_parser("run", help="run SCENARIO (a JSON file, or - for stdin) and print the result JSON")
    p_run.add_argument("scenario")
    p_run.add_argument("--pretty", action="store_true", help="indent the JSON")
    p_rep = sub.add_parser("report", help="write the standalone HTML review of SCENARIO and its one-lever presets")
    p_rep.add_argument("scenario")
    p_rep.add_argument("--out", required=True, help="HTML file to write")
    try:
        args = parser.parse_args(argv)
    except SystemExit as stop:
        return EXIT_OK if stop.code == 0 else EXIT_USAGE_OR_FAULT
    if args.command == "example":
        print(_dump(example(), args.pretty))
        return EXIT_OK
    try:
        text = _read(args.scenario)
    except OSError as err:
        print(f"cannot read {args.scenario}: {err}", file=sys.stderr)
        return EXIT_USAGE_OR_FAULT
    if args.command == "run":
        return _run(text, args.pretty)
    return _report(text, Path(args.out))


if __name__ == "__main__":
    sys.exit(main())
