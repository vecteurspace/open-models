# Vecteur space models

Two experimental engineering models, each with a Rust core, a Python interface
and a command line. The examples use invented inputs. Each computed result records its
scenario digest, assumptions and limits.

| Decision | Change one input | Inspect the result |
| --- | --- | --- |
| [Constellation](constellation/) · Can the service meet a maximum gap? | Restore one missing server receipt at minute 30 | The measured gap falls from 30 to 15 minutes. An incomplete log leaves the verdict open. |
| [Mobility](mobility/) · Can the spacecraft arrive before day 150? | Reduce electric duty from 80% to 70% | Arrival moves from day 139.62 to day 158.60. Check each payload handover separately. |

The examples below each model show how to reproduce these changes and undo
them. Their outcomes depend on the stated assumptions. They establish neither
flight readiness nor the performance of any real network, launcher or vehicle.

## Build for evaluation

The commands below assume a Linux host with Python 3.12 and Rust 1.92.0.
Both projects pin their Cargo dependencies. The Python extensions need a Rust
compiler at build time. Run from the repository root in an isolated environment.

```sh
python3.12 -m venv .venv
. .venv/bin/activate
python -m pip install maturin==1.14.1
(cd constellation && maturin develop --release --locked)
(cd mobility && maturin develop --release --locked)
```

See the [constellation interface](constellation/API.md) and
[mobility interface](mobility/API.md) for units, accepted ranges and how to
distinguish an invalid input, an unsupported scenario and an unsettled result.
Retain the source revision and build identity alongside the input digest when
comparing runs. A matching version number alone cannot establish identical bytes.

## Preview status

Copyright © 2026 Vecteur. All rights reserved. This is a source preview.
No open-source licence has been granted. No binaries are distributed here.
The source snapshot excludes private studies, qualification tooling and
test data. It has a distinct build identity. The upstream Rust dependencies
retain their own licences.
