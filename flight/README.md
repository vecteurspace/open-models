# Flight

One orbit, light, passes and a day in service, for one satellite or a fleet.
Numbers in, numbers out. The Vecteur product calculates the orbits, passes and days in service of a designed
mission with the same code.

| Function | What it gives |
| --- | --- |
| `orbit`, `track`, `compare_models` | Period, node, sunlight and eclipses over a year. Where the satellite is. How far the quick models drift from the integrated orbit |
| `cover` | What a fleet sees of places: gaps, waits, satellites in view, every pass. Also with satellites lost |
| `day` | One satellite in service: power, images, contacts and data, stepped together |
| `look` | Whether an instrument sees the Sun, the Moon or the Earth |
| `decay` | How long a circular orbit lasts in an air that you give, and what it costs to hold it |
| `rocket` | Small laws: propellant, two burns, a low-thrust spiral, disposal, the geometry of a link |

`help(flight.cover)` and its neighbours name every input, unit and result.

## Change the battery

After the [local build](../README.md), run this example in Python.

```python
import vecteur_flight as flight

def lowest(battery_wh):
    """The lowest charge of the battery in three days, as a share."""
    found = flight.day(altitude_km=550, ltan_h=10.5, epoch="2027-03-21", days=3, imaging_share=0.15,
                       camera=dict(seconds=1, gb=0.01), array=dict(power_w=220), loads=dict(base_w=75, payload_w=120),
                       battery=dict(wh=battery_wh), recorder=dict(gb=200))
    return round(found["results"]["battery_min"], 2)

assert lowest(100) == 0.47  # More than half has to stay: too small.
assert lowest(150) == 0.65
assert lowest(100) == 0.47
```

## Known limits

- **The models of the orbit.** `two_body`, `j2` and `j4` are mean orbits: they leave out the short waves
  of J2, up to some kilometres. `numerical` integrates J2, J3 and J4, and on request the Sun, the Moon and
  a simple air. `cover` and `look` take the quick models only. No model has the finer shape of the Earth's gravity or the pressure of sunlight.
  Do not follow a real satellite with them, and do not judge a close approach.
- **Time and shape.** UTC stands for UT1, the pole does not move, light bends nowhere. A satellite is in
  the shadow when the centre of the Sun is behind the Earth. `look` counts the Moon also behind the Earth.
- **A fleet** in `cover` has one altitude and one inclination.
- **A day** has one radio and one camera, and what comes first goes first. A rate that depends on the
  elevation, and the light on a fixed array, are taken in the middle of a step. An array and a battery
  keep their strength: nothing ages.
- **An empty battery stops nothing.** Images and contacts go on, and `unserved` counts the missing energy.
  No time passes to turn between two images. `imaging_share` spreads the work evenly, also over the night.
- **The air.** The package has no atmosphere. `decay` reads the table of densities that you give, on
  circular orbits, and its answer is as good as that table. The Sun decides the density years ahead, and
  nobody knows it well.
- **No answer carries an error.** The package says what its laws give, not how far off they may be.

## What it was held against

`tests/` holds each comparison and its tolerance.

| What | Against | Within |
| --- | --- | --- |
| Integrated orbit after a day | DOP853 of SciPy, with the forces written again | 10 m |
| Sun, and the turn of the Earth | ERFA, 2020 to 2047 | 0.02°, 0.0005° |
| Passes and gaps, seven places, on a round Earth with `j2` | [Constellation](../constellation/), which shares no code with it | 0.5 s |
| Passes of one satellite over one station in a day, on a round Earth with `j4` | SGP4 | 5 s |
| Battery, contacts and images of two days | A plain loop, one second at a time | 0.1 % of the charge, 3 s for an image |
| Fall through a changing air | A general integrator | 0.5 % |
| Two burns, sidereal time, spiral | Published cases of Vallado and Kechichian | As printed |

Some numbers in the tests come from older programs of ours that are not public. They are marked.
**No flown satellite is among these comparisons.** On the default `wgs84` the edges of a pass move
against a round Earth, by 47 seconds at most in one month that we tried, and a few low passes appear
only there. The plain loop covers that for `day`. `cover` was held
against other programs on a round Earth only. No test here covers the laws `link` and `dispose`.

```sh
cd flight
cargo test --release --locked -p vecteur-flight-core
python -m pip install pytest==9.2.0 numpy==2.5.4 scipy==1.18.1 pyerfa==2.0.1.5
python -m pytest tests
```

The comparisons with Constellation and SGP4 are skipped when that package is not installed.

## Licence

Copyright © 2026 VECTEUR SAS. The original source, examples and documentation
are licensed under the [Apache License 2.0](LICENSE).

The dependencies in [Cargo.lock](Cargo.lock), including build dependencies,
are fetched separately. Their licences are as follows.

| Licence expression | Crates |
| --- | --- |
| (MIT OR Apache-2.0) AND Unicode-3.0 | unicode-ident |
| Apache-2.0 WITH LLVM-exception | target-lexicon |
| MIT | zmij |
| MIT OR Apache-2.0 | heck, itoa, libc, once_cell, portable-atomic, proc-macro2, pyo3, pyo3-build-config, pyo3-ffi, pyo3-macros, pyo3-macros-backend, quote, serde, serde_core, serde_derive, serde_json, syn |
| Unlicense OR MIT | memchr |
