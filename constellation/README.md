# Constellation

A time to the next pass, a daily capacity margin and a maximum gap at a
server answer three different questions. Start with a synthetic server log
to see which evidence can clear a 15-minute promise.

## Audit a gap

After the [local build](../README.md), run this example in Python.

```python
import vecteur_constellation as constellation

case = constellation.example("receipt_audit")
data = case["inputs"]

def read():
    result = constellation.simulate(case)
    return result["overall"]["status"], result["overall"]["margin_min"]

assert read() == ("fails", -15)
event = dict(data["records"][1], message_id="V1-extra", receipt_min=30)
data["records"].insert(2, event)
assert read() == ("meets", 0)
data["logging_complete"] = False
assert read() == ("undetermined", None)
data["logging_complete"] = True
data["records"].remove(event)
assert read() == ("fails", -15)
```

## Inspect the assumptions

- `fleet_access` propagates individual synthetic TLEs with SGP4. Drop a plane
  and inspect the site and interval of the largest gap. `bent_pipe_access`
  requires the same satellite to see a terminal and a gateway at once.
- `regional_capacity` changes the verdict when the same demand moves into
  a hotspot. The model assumes 10% contention loss. Simultaneous disjoint beams
  must each serve an equal number of whole terminals.
- `queue_probe` traces delayed traffic. `fleet_service` models a finite
  store-and-forward system. A simulated delivery remains a model result.

The geometry uses spherical sites, simplified Earth rotation and clipped
study boundaries. A secular J2 calculation and an integrated orbit can
differ because of both initialisation and propagation. The [Australia example](examples/paper_capez_table5_approach.json)
uses four satellites in four planes at 30° inclination. The comparison value
of 96 minutes comes from [Capez et al., Table V, Australia, minimum satellites](https://doi.org/10.1109/TAES.2022.3185970).
The grid, study duration and elevation mask are illustrative assumptions.
This compares a geometric gap. It does not establish a delivery time.
See [API.md](API.md) for definitions, units and resolution rules.

## Licence

Copyright © 2026 VECTEUR SAS. The original source, examples and documentation
are licensed under the [Apache License 2.0](LICENSE).

The dependencies in [Cargo.lock](Cargo.lock), including build dependencies,
are fetched separately. Their licences are as follows.

| Licence expression | Crates |
| --- | --- |
| (MIT OR Apache-2.0) AND Unicode-3.0 | unicode-ident |
| Apache-2.0 WITH LLVM-exception | target-lexicon |
| MIT | sgp4, zmij |
| MIT OR Apache-2.0 | autocfg, chrono, heck, itoa, libc, num-traits, once_cell, portable-atomic, proc-macro2, pyo3, pyo3-build-config, pyo3-ffi, pyo3-macros, pyo3-macros-backend, quote, serde, serde_core, serde_derive, serde_json, syn |
| Unlicense OR MIT | memchr |
