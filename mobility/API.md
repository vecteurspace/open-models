# vecteur_mobility API contract

Input schema `vecteur.mobility.scenario/1`, result schema `vecteur.mobility.result/2`.
Canonical fixture: `python/vecteur_mobility/data/example_scenario.json` (returned by `example()`).

## Python

```python
import vecteur_mobility as vm
import json
scenario = vm.example()            # dict, a fresh copy of the fixture
result = vm.simulate(scenario)     # dict, JSON-compatible; status "computed" or "unsupported"
text = json.dumps(scenario)
vm.simulate_json(text)             # same, from JSON text (duplicate keys refused)
vm.ScenarioError                   # invalid input; .errors = [{"code", "path", "message"}], all at once
vm.__version__                     # package version = engine version (one owner: the Cargo workspace)
```

Every input key below is required, except `force_model.sun_moon`, which counts as `false` when it
is absent. *Nullable* keys must be present and may be `null`. Unknown keys, wrong types, booleans
for numbers, NaN or Infinity, non-string object keys, tuples or other non-JSON Python types, a
wrong schema string and out-of-range values raise `ScenarioError` before any computation. An
internal fault (a non-finite result) raises `RuntimeError`; it is a defect, never an answer.

Error codes in `ScenarioError.errors[].code` and in the command's invalid report:

| Code | Meaning |
|---|---|
| `invalid_json` | The text is not one JSON object (syntax, duplicate key, NaN literal) |
| `missing_key` | A required key is absent |
| `unknown_key` | A key the schema does not define |
| `wrong_type` | Wrong JSON type, a boolean for a number, a non-string key, a non-JSON Python value |
| `not_finite` | NaN or an infinity in a Python value |
| `out_of_range` | A number outside its stated range |
| `unsupported_value` | A string outside its allowed set (schema, law, rule, propulsion) |
| `bad_format` | A string that does not match its format (`epoch_utc`) |
| `inconsistent` | Values that contradict each other (for example loads above the separated mass) |
| `duplicate` | A repeated customer id |

## CLI

```text
python -m vecteur_mobility example [--pretty]                 # the fixture scenario JSON
python -m vecteur_mobility run SCENARIO.json|- [--pretty]     # the result JSON
python -m vecteur_mobility report SCENARIO.json --out review.html   # standalone HTML review
```

Exit codes: `0` result written (whatever the verdict), `1` usage error or engine fault (message on
stderr), `2` invalid input (JSON `{"status": "invalid", "errors": [...]}` on stdout), `3` result
status `unsupported`. `run` prints the same JSON value that `simulate` returns.

## Input keys

Units are in the key names. Ranges are inclusive unless written with `(` or `)`.

| Path | Type | Range | Meaning |
|---|---|---|---|
| `schema` | str | `vecteur.mobility.scenario/1` | Input version |
| `case.id` | str | 1-200 chars | Identity, echoed |
| `case.title` | str | 1-200 chars | Echoed |
| `case.origin` | str | 1-200 chars | Provenance label, echoed |
| `epoch_utc` | str | `YYYY-MM-DDTHH:MM:SSZ`, years 2000-2099 | Separation instant; sets Sun direction and distance |
| `spacecraft.separated_mass_kg` | num | 100-20000 | Wet mass at separation |
| `spacecraft.chemical_propellant_loaded_kg` | num | >= 0 | Chemical propellant on board (a requirement, never a stop) |
| `spacecraft.electric_propellant_loaded_kg` | num | >= 0 | Electric propellant on board; loads sum < separated mass |
| `initial_orbit.perigee_altitude_km` | num | 150-40000 | Above the 6378.137 km equatorial radius. The orbit given is the mean one (see "Mean orbit") |
| `initial_orbit.apogee_altitude_km` | num | >= perigee, <= 100000 | Of the mean orbit: the altitude that the spacecraft reaches |
| `initial_orbit.inclination_deg` | num | 0-90 | To the Earth equator (mean of date, treated as inertial) |
| `initial_orbit.raan_deg` | num | [0, 360) | |
| `initial_orbit.argument_of_perigee_deg` | num | [0, 360) | Separation happens at perigee |
| `chemical_engine.thrust_n` | num | 1-10000 | Constant thrust |
| `chemical_engine.isp_s` | num | 150-470 | Specific impulse |
| `chemical_phase.target_perigee_altitude_km` | num | initial perigee to initial apogee | Perigee after the apogee burns |
| `chemical_phase.target_inclination_deg` | num | 0 to initial inclination | Planned inclination after the burns (see "Plane change") |
| `chemical_phase.burns` | int | 0-12 | Equal burns; 0 only if the targets equal the initial orbit |
| `chemical_phase.revolutions_before_first_burn` | int | 0-50 | Revolutions coasted after the first apogee |
| `chemical_phase.revolutions_between_burns` | int | 1-50 | Revolutions waited between apogee burns |
| `electric_propulsion.thrusters_installed` | int | 1-8 | |
| `electric_propulsion.thrust_per_thruster_mn` | num | 1-2000 | Fixed operating point |
| `electric_propulsion.isp_s` | num | 500-5000 | |
| `electric_propulsion.input_power_per_thruster_w` | num | 50-20000 | Power one operating thruster draws |
| `electric_propulsion.array_power_bol_w` | num | 50-50000 | Array output at separation, at that day's Sun distance; scales with the inverse square of the Sun distance |
| `electric_propulsion.bus_power_w` | num | 0-50000, < array power | Housekeeping load served first |
| `electric_propulsion.array_power_loss_per_year` | num | 0-0.5 | Loss linear in time, fraction per Julian year, on top of the distance law |
| `electric_propulsion.duty_cycle` | num | (0, 1] | Fraction of eligible (sunlit, effective) time firing |
| `electric_propulsion.start_delay_days` | num | 0-60 | From the last burn (or separation) to the first firing. The orbit coasts, and J2 turns its node and perigee |
| `electric_steering.law` | str | `q_law` | Petropoulos Q-law on a, e, i (only law supported) |
| `electric_steering.weights.semi_major_axis` | num | 0.01-100 | Q-law weight (path control) |
| `electric_steering.weights.eccentricity` | num | 0.01-100 | Q-law weight (path control) |
| `electric_steering.weights.inclination` | num | 0.01-100 | Q-law weight (path control) |
| `electric_steering.coast_effectivity_threshold` | num | 0-0.95 | Coast where relative effectivity is lower (0 = never) |
| `arrival.semi_major_axis_tolerance_km` | num | 1-500 | Arrival when all three tolerances hold |
| `arrival.eccentricity_tolerance` | num | 0.0001-0.05 | |
| `arrival.inclination_tolerance_deg` | num | 0.001-1 | |
| `arrival.max_transfer_days` | num | 1-2000 | Integration stops; status `not_converged` beyond |
| `force_model.j2` | bool | | Secular J2 drift of node and perigee in the electric phase and in the wait before it |
| `force_model.earth_shadow` | bool | | No electric thrust in the cylindrical umbra |
| `force_model.sun_moon` | bool, optional | | Pull of the Sun and the Moon, averaged over each revolution, in the electric phase and in the wait before it. Their places come from short series, within 0.4 degrees and 0.4 % of ERFA `moon98` for the Moon from 2000 to 2050 |
| `numerics.step_days` | num | 0.01-5 (envelope <= 0.5) | Largest RK4 step of the averaged electric phase |
| `numerics.nodes_per_orbit` | int | 24-720 (envelope >= 96) | Mean-anomaly nodes of the orbit average |
| `requirements.min_arrival_mass_kg` | num | > 0 | Mass at GEO arrival must be at least this |
| `requirements.arrival_deadline_day` | num | (0, 2000] | Day counted from separation |
| `requirements.arrival_deadline_rule` | str | `strictly_before`, `on_or_before` | Exact comparison, no tolerance |
| `service` | obj, nullable | | `null`: the transfer question only |
| `service.station_acquisition_days` | num | 0-120 | Arrival to the first slot (end-of-raising phasing folded in) |
| `service.max_drift_rate_deg_per_day` | num | 0.01-10 | Relocation drift-rate cap |
| `service.reserve.delta_v_m_s` | num | 0-3000 | Kept after the last handover |
| `service.reserve.propulsion` | str | `electric`, `chemical` | Propellant holding the reserve |
| `service.customers[].id` | str | 1-40 chars, unique | 1 to 4 customers |
| `service.customers[].cargo_mass_kg` | num | >= 0 | Released at handover; total < non-propellant mass |
| `service.customers[].longitude_deg` | num | [0, 360) east | Handover slot |
| `service.customers[].handover_operations_days` | num | 0-60 | Slot arrival to completed handover |
| `service.customers[].deadline_day` | num | (0, 2000] | Hard deadline from separation |
| `service.customers[].deadline_rule` | str | `strictly_before`, `on_or_before` | |
| `service.customers[].fee` | num | >= 0 | Paid in full only when the deadline holds in an achievable order |
| `service.order` | list[str] | a permutation of the ids | Contracted handover order |
| `service.money.unit` | str | 1-16 chars | Label only, never converted |
| `service.money.mission_cost` | num | >= 0 | Fixed cost |
| `service.money.operations_cost_per_day` | num | >= 0 | From separation to the last handover |
| `study` | obj, nullable | | `null`: no frontier and no order study |
| `study.chemical_fraction_points` | list[num] | 1-21 values in [0, 1], increasing | Frontier sweep, below |
| `study.evaluate_all_orders` | bool | | Evaluate every handover order |

**Mean orbit.** `initial_orbit` is the orbit without the swings that J2 makes within each
revolution. A launch provider often states the orbit at injection, near perigee. There the same
transfer orbit to GEO shows an apogee up to 190 km higher, and one that reaches 60,000 km about
400 km higher. Average such a state over one revolution before you enter it. In 1,222 flights by
direct integration the two readings moved the arrival by at most 1.7 days.

**Plane change.** Each apogee burn changes the speed and turns the velocity about the radius vector
by the planned share of `initial inclination - target_inclination_deg`. On the line of nodes this
reaches the planned inclination exactly. Off it the plane reached follows
`cos i' = cos i cos d + sin i |cos u| sin d` (u the apogee's argument of latitude): it is less
inclined than planned only down to the apogee latitude `asin(sin i sin u)`, and the electric
phase removes the rest. Burns that change the plane need the apogee within 5 deg of the line of
nodes (check `apogee_node_offset_deg`, applied to the main plan and to every frontier point).

**Chemical share (frontier).** Point `s` puts the chemical targets on the straight line, in apogee
velocity space, from the initial apogee velocity to the circular equatorial velocity at the apogee
radius: `s = 0` is all electric, `s = 1` all chemical. Each point keeps the scenario's burn count
(at least one when `s > 0`), the hardware, the loads and the separated mass.

**Propellant loads are requirements, not stops.** Each phase flies its physics and reports the
propellant it needs; a need above the load fails the `chemical_propellant` or
`electric_propellant` requirement, the verdict and the frontier's `within_loads` and `meets_both`.
A numerical guard stops a phase only if the mass would fall to half the separated mass (status
`mass_guard`; when the chemical phase already leaves the vehicle there, the electric phase cannot
start and the result says so).

## Decision rule: settled, open and withheld

Every decision is computed in four states: as computed (nominal), under the refined integration
(half the step, twice the nodes), at the pessimistic edge and at the optimistic edge. The numerical
band is `2 x |refined - nominal|` for the arrival day and mass. The pessimistic edge moves the
arrival later and lighter by the model-error allowance (1.5 % of the electric time and propellant,
plus the finite-burn allowance on each chemical burn) plus the band; the optimistic edge moves it
earlier and heavier by the band. A requirement is `settled` when it is met in all four states or
missed in all four. An averaged flight cannot place an arrival within a revolution, and the
optimistic edge moves by the band alone. Allow one revolution on either side, however long the
electric phase is.

**What the 1.5 % stands on.** Two programs that share no code flew 1,608 drawn transfers step by step,
under J2, the Sun and the Moon. They steered with the weights 1, 1, 1 or 1, 0.5, 2 for the semi-major
axis, the eccentricity and the inclination, without a coasting threshold or a chemical burn. Their
largest accelerations were 8e-6 to 3e-4 m/s2. With one revolution allowed on either side, 1,605
arrived between the two edges. With other weights, some with a threshold, 23 of 167 did not: one
arrived 187 days after the late edge and five never did. Check such a transfer by direct integration.

The four states do not hold a pull that the scenario leaves out. Without `force_model.sun_moon` a
slow transfer from 35,313 x 35,786 km arrives on day 398, and with it on day 314.

**Two ways to turn the plane.** The steering turns the plane on the side of the orbit where that goes
fastest. When the perigee passes 90 or 270 deg from the node, both sides are equal, and a hair decides
between them. J2 turns the perigee while the thrust works, so a launch can stand on that edge although
its perigee is far from these angles at the first firing. The weaker the thrust, the farther it can be.
The two sides can arrive months apart: one launch, with its perigee 56 deg from the node at the first
firing, arrives on day 718 with an `argument_of_perigee_deg` of 47.9 and on day 616 with 48.4. The four
states above stand on one side, so a verdict can read settled although the launch has two arrival days.
Whatever the angle, fly the scenario again with `argument_of_perigee_deg` one degree lower and one
degree higher. A circular orbit has its perigee anywhere. Fly it again with an eccentricity of 0.001
and the perigee at either node. The days differed by up to 5 there.

- `answer.verdict` is `yes` when every requirement is met in all four states, `no` when at least
  one requirement is missed in every state, and `open` when the states disagree. `answer.reasons`
  then names each unsettled requirement with its values in the four states.
- Frontier flags (`within_loads`, `meets_mass`, `meets_deadline`, `meets_both`) are `true` or
  `false` only when all four states agree, otherwise `null`; `reason` says what was withheld.
- A handover is flown only if the vehicle as loaded arrived (both loads cover the transfer) and
  each relocation before it has electric propellant and an operating thruster; the order stops at
  the first one that cannot be flown (`blocked`). An order is `achievable` when every handover is
  flown and the reserve is kept after the last one.
- A fee is `earned` only when the order is achievable and the deadline holds in all four states,
  `forfeited` when the order is not achievable or the deadline is missed in all four, and
  `withheld` when the states disagree. `deadline_met` is `null` when the states disagree on
  whether the handover is flown on time; `reason` names the state that differs and why.
- `service.best_order` is chosen only among orders achievable in all four states: highest balance
  of earned fees, then most deadlines met, then earliest last handover. With none, it is `null` and
  `service.reason` says so.

Rules are exact: an arrival on the deadline day misses `strictly_before` and meets
`on_or_before`, with no tolerance. A deadline or mass limit that lies between the pessimistic and
optimistic edges is reported open or withheld, so equality is never decided by rounding alone.

## Result keys

`status` is `computed` or `unsupported` (typed refusal: the scenario is valid but outside the
tested envelope; `unsupported[]` names each failed check and every number section is `null`).

| Path | Type | Meaning |
|---|---|---|
| `schema` | str | `vecteur.mobility.result/2` |
| `status` | str | `computed` or `unsupported` |
| `unsupported` | list | Empty when computed |
| `unsupported[].code` | str | Envelope check id |
| `unsupported[].path` | str | Input path to change |
| `unsupported[].reason` | str | Value, limit and why |
| `model.package` | str | `vecteur-mobility` |
| `model.version` | str | Equals `vecteur_mobility.__version__` |
| `model.engine` | str | `mobility-core` |
| `model.engine_build` | str | `sha256:` digest of the engine source the binary was built from (Cargo.toml, build.rs, src) |
| `model.input_sha256` | str | SHA-256 of the scenario as read, re-serialised canonically (see "Identity") |
| `model.electric_method` | str | Method statement |
| `model.chemical_method` | str | Method statement |
| `model.constants.mu_earth_m3_s2` | num | Constants used (one definition each) |
| `model.constants.earth_radius_m` | num | |
| `model.constants.j2` | num | |
| `model.constants.earth_rotation_rate_rad_s` | num | |
| `model.constants.g0_m_s2` | num | |
| `model.constants.geo_radius_m` | num | From Kepler's third law with the constants above |
| `model.constants.perigee_floor_altitude_m` | num | Lowest perigee accepted (no drag model) |
| `model.constants.astronomical_unit_m` | num | Only with `force_model.sun_moon` |
| `model.constants.mu_sun_m3_s2` | num | Only with `force_model.sun_moon` |
| `model.constants.mu_moon_m3_s2` | num | Only with `force_model.sun_moon` |
| `case.id` | str | Echo |
| `case.title` | str | Echo |
| `case.origin` | str | Echo |
| `case.epoch_utc` | str | Echo |
| `answer.question` | str | The transfer question in words |
| `answer.verdict` | str | `yes`, `no` or `open` (see "Decision rule") |
| `answer.reasons` | list[str] | One sentence per deciding fact; why the verdict is open when it is |
| `answer.arrival_day` | num, nullable | Null without arrival |
| `answer.arrival_mass_kg` | num, nullable | |
| `answer.mass_margin_kg` | num, nullable | Arrival mass minus minimum |
| `answer.time_margin_days` | num, nullable | Deadline minus arrival day |
| `answer.numerical_check` | obj, nullable | Rerun at half the step and twice the nodes (null without arrival) |
| `answer.numerical_check.refined_step_days` | num | |
| `answer.numerical_check.refined_nodes_per_orbit` | int | |
| `answer.numerical_check.arrival_day_change` | num, nullable | Refined minus nominal |
| `answer.numerical_check.arrival_mass_change_kg` | num, nullable | Refined minus nominal |
| `answer.numerical_check.band_days` | num, nullable | Numerical band on the arrival day, both ways |
| `answer.numerical_check.band_kg` | num, nullable | Numerical band on the arrival mass, both ways |
| `answer.numerical_check.verdict_unchanged` | bool | The refined run meets the same requirements |
| `answer.uncertainty` | obj, nullable | Pessimistic edge of the model-error allowance plus the band (null without arrival) |
| `answer.uncertainty.arrival_later_by_up_to_days` | num | |
| `answer.uncertainty.arrival_mass_lower_by_up_to_kg` | num | |
| `answer.uncertainty.verdict_at_bound` | str | `yes` or `no` at the pessimistic edge |
| `answer.uncertainty.verdict_robust` | bool | Same as computed at the pessimistic edge |
| `answer.uncertainty.basis` | list[str] | Where each allowance comes from and what it excludes |
| `requirements[].id` | str | `arrival_mass`, `arrival_deadline`, `chemical_propellant`, `electric_propellant`, `transfer_converged`, `perigee_floor` |
| `requirements[].quantity` | str | |
| `requirements[].unit` | str | |
| `requirements[].value` | num, nullable | Null without arrival (arrival rows) |
| `requirements[].limit` | num | |
| `requirements[].rule` | str | `>=`, `<`, `<=` |
| `requirements[].met` | bool | As computed |
| `requirements[].settled` | bool | Met or missed in all four states |
| `requirements[].margin` | num, nullable | Positive when met with room |
| `transfer.initial_orbit.semi_major_axis_km` | num | |
| `transfer.initial_orbit.eccentricity` | num | |
| `transfer.initial_orbit.inclination_deg` | num | |
| `transfer.initial_orbit.perigee_altitude_km` | num | |
| `transfer.initial_orbit.apogee_altitude_km` | num | |
| `transfer.initial_orbit.period_hours` | num | |
| `transfer.chemical.delta_v_m_s` | num | Impulsive total |
| `transfer.chemical.propellant_kg` | num | Needed (compare with the load) |
| `transfer.chemical.end_day` | num | Last burn (0 without burns) |
| `transfer.chemical.max_burn_arc_deg` | num | Largest arc one burn sweeps |
| `transfer.chemical.orbit_after.semi_major_axis_km` | num | Same keys as `initial_orbit` |
| `transfer.chemical.orbit_after.eccentricity` | num | |
| `transfer.chemical.orbit_after.inclination_deg` | num | Plane reached, from the apogee position |
| `transfer.chemical.orbit_after.perigee_altitude_km` | num | |
| `transfer.chemical.orbit_after.apogee_altitude_km` | num | |
| `transfer.chemical.orbit_after.period_hours` | num | |
| `transfer.chemical.burns[].index` | int | 1-based |
| `transfer.chemical.burns[].day` | num | Apogee passage |
| `transfer.chemical.burns[].delta_v_m_s` | num | |
| `transfer.chemical.burns[].mass_before_kg` | num | |
| `transfer.chemical.burns[].mass_after_kg` | num | |
| `transfer.chemical.burns[].propellant_kg` | num | |
| `transfer.chemical.burns[].duration_s` | num | At constant thrust |
| `transfer.chemical.burns[].arc_deg` | num | Orbit arc swept while firing |
| `transfer.chemical.burns[].perigee_altitude_after_km` | num | |
| `transfer.chemical.burns[].inclination_after_deg` | num | |
| `transfer.chemical.burns[].period_after_hours` | num | |
| `transfer.electric.status` | str | `converged`, `not_converged`, `power_insufficient`, `mass_guard`, `step_budget_exhausted` |
| `transfer.electric.start_day` | num | |
| `transfer.electric.end_day` | num | Arrival day when converged |
| `transfer.electric.duration_days` | num | |
| `transfer.electric.delta_v_m_s` | num | Rocket equation on the electric mass change |
| `transfer.electric.propellant_kg` | num | Needed (compare with the load) |
| `transfer.electric.thrusting_hours` | num | Time firing (duty included) |
| `transfer.electric.thruster_hours_total` | num | Summed over operating thrusters |
| `transfer.electric.eclipse_fraction` | num | Of the electric phase |
| `transfer.electric.coast_fraction` | num | Sunlit time coasted for low effectivity |
| `transfer.electric.revolutions` | num | |
| `transfer.electric.min_perigee_altitude_km` | num | Of the electric phase (its start state included) |
| `transfer.electric.thrusters_operating_min` | int | What the array supported |
| `transfer.electric.thrusters_operating_max` | int | |
| `transfer.electric.max_acceleration_m_s2` | num | Firing acceleration before duty (envelope check) |
| `transfer.electric.final_elements.semi_major_axis_km` | num | |
| `transfer.electric.final_elements.eccentricity` | num | |
| `transfer.electric.final_elements.inclination_deg` | num | |
| `transfer.arrival` | obj, nullable | Null without arrival |
| `transfer.arrival.day` | num | |
| `transfer.arrival.mass_kg` | num | |
| `transfer.arrival.chemical_propellant_remaining_kg` | num | Load minus need (negative = short) |
| `transfer.arrival.electric_propellant_remaining_kg` | num | Load minus need (negative = short) |
| `history.day` | list[num] | Column arrays, one row per point (at most about 1500) |
| `history.phase` | list[str] | `chemical` or `electric` |
| `history.mass_kg` | list[num] | |
| `history.semi_major_axis_km` | list[num] | |
| `history.eccentricity` | list[num] | |
| `history.inclination_deg` | list[num] | |
| `history.perigee_altitude_km` | list[num] | |
| `history.apogee_altitude_km` | list[num] | |
| `history.thrust_fraction` | list[num] | Firing fraction of the preceding interval |
| `history.thrusters_operating` | list[int] | What the array supported |
| `service` | obj, nullable | Null when the input `service` is null |
| `service.status` | str | `evaluated` or `not_evaluated` (no arrival, or the vehicle as loaded cannot reach GEO) |
| `service.reason` | str, nullable | Why not evaluated, or why no order is recommended |
| `service.order` | list[str] | Contracted order |
| `service.best_order` | list[str], nullable | See "Decision rule"; null when no order is achievable in all four states or not evaluated |
| `service.given_order_is_best` | bool, nullable | Null when `best_order` is null |
| `service.orders_evaluated` | list | Empty when not evaluated; otherwise one plan per evaluated order |
| `service.plan` | obj, nullable | The contracted order's plan; null when not evaluated. `service.orders_evaluated[]` has the same shape |
| `service.plan.order` | list[str] | |
| `service.plan.achievable` | bool, nullable | Every handover flown and the reserve kept; null when the four states disagree |
| `service.plan.reason` | str, nullable | Why the order is not achievable, or which state differs |
| `service.plan.events[].customer` | str | |
| `service.plan.events[].flown` | bool | As computed |
| `service.plan.events[].blocked` | str, nullable | `transfer_short`, `relocation_propellant`, `relocation_power`, `earlier_handover` |
| `service.plan.events[].slot_arrival_day` | num, nullable | Null when not flown |
| `service.plan.events[].handover_day` | num, nullable | Null when not flown |
| `service.plan.events[].deadline_day` | num | |
| `service.plan.events[].deadline_rule` | str | |
| `service.plan.events[].deadline_margin_days` | num, nullable | Deadline minus handover day |
| `service.plan.events[].deadline_met` | bool, nullable | Flown on time in all four states; null when they disagree |
| `service.plan.events[].fee` | num | |
| `service.plan.events[].fee_status` | str | `earned`, `forfeited` or `withheld` |
| `service.plan.events[].fee_earned` | num | Fee when earned, else 0 |
| `service.plan.events[].cargo_mass_kg` | num | |
| `service.plan.events[].mass_before_kg` | num | |
| `service.plan.events[].mass_after_kg` | num | Cargo kept on board when not flown |
| `service.plan.events[].drift` | obj, nullable | Null for the first slot |
| `service.plan.events[].drift.from_longitude_deg` | num | |
| `service.plan.events[].drift.to_longitude_deg` | num | |
| `service.plan.events[].drift.angle_deg` | num | Short way round |
| `service.plan.events[].drift.duration_days` | num | |
| `service.plan.events[].drift.delta_v_m_s` | num | |
| `service.plan.events[].drift.propellant_kg` | num | Electric propellant the relocation needs |
| `service.plan.events[].reason` | str, nullable | Why not flown, or why the deadline or the fee is withheld |
| `service.plan.reserve.propulsion` | str | |
| `service.plan.reserve.delta_v_m_s` | num | |
| `service.plan.reserve.required_propellant_kg` | num | At the final mass |
| `service.plan.reserve.available_propellant_kg` | num | Load minus every flown need |
| `service.plan.reserve.margin_kg` | num | |
| `service.plan.reserve.met` | bool | |
| `service.plan.relocation_propellant_sufficient` | bool | Every relocation flown had its electric propellant |
| `service.plan.money.unit` | str | |
| `service.plan.money.fees_earned` | num | |
| `service.plan.money.fees_forfeited` | num | |
| `service.plan.money.fees_withheld` | num | Neither counted nor forfeited |
| `service.plan.money.costs` | num | Fixed plus daily to the last handover |
| `service.plan.money.balance` | num | Earned minus costs |
| `service.plan.money.break_even_gap` | num | Costs minus earned, at least 0 |
| `service.plan.last_handover_day` | num, nullable | |
| `service.plan.all_deadlines_met` | bool, nullable | Null when any event's `deadline_met` is null |
| `frontier` | list, nullable | Null without a study |
| `frontier[].chemical_fraction` | num | `s` |
| `frontier[].target_perigee_altitude_km` | num | Chemical targets at `s` |
| `frontier[].target_inclination_deg` | num | Planned |
| `frontier[].burns` | int | |
| `frontier[].status` | str | `computed`, `unsupported` or an electric status |
| `frontier[].reason` | str, nullable | Why a point is refused, has no arrival, or what is withheld |
| `frontier[].chemical_delta_v_m_s` | num, nullable | Null unless computed |
| `frontier[].electric_delta_v_m_s` | num, nullable | |
| `frontier[].chemical_propellant_kg` | num, nullable | |
| `frontier[].electric_propellant_kg` | num, nullable | |
| `frontier[].inclination_after_burns_deg` | num, nullable | Plane reached by the burns |
| `frontier[].within_loads` | bool, nullable | Both needs within the scenario's loads in all four states |
| `frontier[].arrival_day` | num, nullable | |
| `frontier[].arrival_mass_kg` | num, nullable | |
| `frontier[].meets_mass` | bool, nullable | |
| `frontier[].meets_deadline` | bool, nullable | |
| `frontier[].meets_both` | bool, nullable | Every requirement of the main verdict, loads included, in all four states |
| `frontier[].settled` | bool, nullable | Every requirement settled at this point; null unless computed |
| `assumptions` | list[str] | What the model takes as given |
| `limits` | list[str] | What it does not establish |
| `envelope.checks[].id` | str | Envelope check |
| `envelope.checks[].path` | str | Input path it constrains |
| `envelope.checks[].value` | num | |
| `envelope.checks[].limit` | num | |
| `envelope.checks[].rule` | str | `<=` or `>=` |
| `envelope.checks[].inside` | bool | |
| `envelope.checks[].note` | str | Why the limit exists |

**Verdict and service.** `answer.verdict` is about the transfer only. Handover deadlines, fees, the
reserve and the balance are in `service` and never change the transfer verdict.

**Identity and determinism.** `model.input_sha256` is the SHA-256 of the scenario as the engine
read it, re-serialised with sorted keys, compact separators, UTF-8 and shortest round-trip numbers,
so the same scenario gives the same digest from a file, from stdin or from a Python dict.
`model.engine_build` identifies the engine source. Identical scenario bytes on the same engine
build give identical result bytes. Numbers are parsed exactly (correctly rounded), so a value read
back from a result compares as written.

## Package conventions

1. `input_sha256` is computed by the engine over its own canonical re-serialisation, not over the
   text the door passed in. The CLI passes file text unchanged, so hashing it raw would give the
   same scenario two digests. Numbers are written by the engine's shortest round-trip formatter:
   they match Python's `json.dumps(..., sort_keys=True, separators=(",", ":"), ensure_ascii=False)`
   except for exponents (`1e-7` here, `1e-07` in Python).
2. Refusals list `unsupported[].code` (the envelope check id), `path` and `reason`; the check's
   value and limit are in `reason` and in `envelope.checks[]`.
3. An engine fault exits 1 on the command line with the message on stderr; the Python door raises
   `RuntimeError`. Neither is a JSON result.
4. `model.package` is the distribution name `vecteur-mobility`; the import name is
   `vecteur_mobility`.
