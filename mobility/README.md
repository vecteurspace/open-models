# Mobility

Start with a hybrid chemical and electric transfer to geostationary orbit.
A change in the fraction of time available for electric propulsion can
reverse the answer to an arrival deadline.

## Change electric duty

After the [local build](../README.md), run this example in Python.

```python
import vecteur_mobility as mobility

case = mobility.example()
case["study"] = None

def arrival(duty):
    case["electric_propulsion"]["duty_cycle"] = duty
    answer = mobility.simulate(case)["answer"]
    return answer["verdict"], round(answer["arrival_day"], 2)

assert arrival(0.80) == ("yes", 139.63)
assert arrival(0.70) == ("no", 158.63)
assert arrival(0.80) == ("yes", 139.63)
```

## Let the Sun and the Moon pull

A scenario leaves them out unless it asks for them. They turn the plane and
move the perigee, also while the electric start waits.

```python
def pulled(duty):
    case["force_model"]["sun_moon"] = True
    return arrival(duty)

assert pulled(0.80) == ("yes", 140.05)
assert pulled(0.70) == ("no", 159.22)
```

## Give the mean orbit

`initial_orbit` is the mean orbit. Its apogee is the altitude that the
spacecraft reaches. The orbit that a launch provider states at injection, near
perigee, shows an apogee up to 190 km higher for a transfer to GEO.

## Look for a second arrival day

The steering can stand between two ways of turning the plane, and then a hair
decides. The arrival jumps there, by days or by months, and both answers read
settled. The Earth's flattening turns the perigee during the flight, so no angle
at the start is safe. Fly every scenario again with the perigee one degree lower
and one degree higher. See
[API.md](API.md#decision-rule-settled-open-and-withheld).

## Know what the range holds

The range around an arrival was tested with two settings of the steering
weights, 1, 1, 1 and 1, 0.5, 2. With others the arrival can lie far outside it.
The range never holds the pull of the Sun and the Moon when a scenario leaves it
out. See [API.md](API.md#decision-rule-settled-open-and-withheld).

## Inspect both contracts

The [examples](examples/) include a deadline inside the uncertainty band,
insufficient power and an unsupported initial inclination. Examine the
arrival mass, relocation order, each handover deadline and reserve before
crediting a fee. Arriving on time can still leave a contract unpaid.

Electric steering uses Q-law feedback. The numerical allowance reflects
sampled cases. It gives no bound on the gap to an optimal trajectory.
Published high-acceleration comparisons can exceed this model's envelope,
and a duration ceiling differs from a fixed-duration transfer. No flight
data or hardware qualification is implied. See [API.md](API.md).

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
