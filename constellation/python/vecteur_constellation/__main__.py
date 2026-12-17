"""Command line: ``python -m vecteur_constellation {example [NAME] | run FILE|- | names | version}``.

Results, refusals and invalid-input reports print as JSON on standard output. Exit codes:
0 computed, 3 refused (status ``unsupported``), 2 invalid scenario
(``{"status": "invalid", "errors": [...]}``), 1 usage error or internal fault.
"""

from __future__ import annotations

import json
import sys

from . import ScenarioError, __version__, example, example_names, simulate_json

USAGE = "usage: python -m vecteur_constellation {example [NAME] | run SCENARIO.json|- | names | version}"


def _read(source: str) -> str:
    if source == "-":
        return sys.stdin.read()
    with open(source, encoding="utf-8") as handle:
        return handle.read()


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) in (1, 2) and args[0] == "example":
        names = example_names()
        name = args[1] if len(args) == 2 else names[0]
        if name not in names:
            print(f"unknown example `{name}`; choose one of {', '.join(names)}", file=sys.stderr)
            return 1
        print(json.dumps(example(name), indent=2, ensure_ascii=False))
        return 0
    if len(args) == 2 and args[0] == "run":
        try:
            text = _read(args[1])
        except (OSError, UnicodeDecodeError) as error:
            print(f"cannot read {args[1]}: {error}", file=sys.stderr)
            return 1
        try:
            result = simulate_json(text)
        except ScenarioError as error:
            print(json.dumps({"status": "invalid", "errors": error.errors}, ensure_ascii=False))
            return 2
        except RuntimeError as error:
            print(f"internal fault (a defect, please report it): {error}", file=sys.stderr)
            return 1
        print(json.dumps(result, ensure_ascii=False))
        return 0 if result["status"] == "computed" else 3
    if args == ["names"]:
        print(json.dumps(example_names()))
        return 0
    if args == ["version"]:
        print(json.dumps({"version": __version__}))
        return 0
    print(USAGE, file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
