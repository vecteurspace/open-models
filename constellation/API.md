# vecteur_constellation — API contract

This page describes scenario schema `vecteur.constellation.scenario/1` and result schema
`vecteur.constellation.result/1`, package 0.4.0. See [what changed](#changes-in-040).

```python
import vecteur_constellation as vc
vc.__version__                          # "0.4.0"
vc.example_names()                      # bundled examples; the first is the default
scenario = vc.example()                 # the flagship fleet_service scenario, as a fresh dict
scenario = vc.example("queue_probe")    # unknown name: ValueError
result = vc.simulate(scenario)          # dict; raises vc.ScenarioError for an invalid scenario
text = vc.canonical_json(scenario)      # the exact text the core receives
result = vc.simulate_json(text)         # the same from JSON text; duplicate keys and NaN refused
```

```text
python -m vecteur_constellation example [NAME]    scenario JSON                    exit 0 (unknown NAME: 1)
python -m vecteur_constellation run FILE.json|-   result JSON on standard output   exit 0 computed
                                                  refusal (status unsupported)     exit 3
                                                  {"status":"invalid","errors":[…]}  exit 2
                                                  unreadable file, usage, internal fault: message on stderr, exit 1
python -m vecteur_constellation names | version
vecteur-constellation …                           the same commands as an installed script
```

The `run` command prints exactly the value `simulate` returns for the same file. The gate
checks this on every example.

## Rules for every input

- **Strict JSON.** Unknown keys, missing keys and wrong types are refused, including an
  integer field given `1.0`. Duplicate keys at any depth, trailing text, `NaN` and
  infinities are refused, both by the Python layer and by the core itself.
- **No defaults.** A value that may be absent is still required and takes `null`.
- **Units are in the key suffix:** `_km`, `_deg`, `_s`, `_min`, `_h`, `_eur`, `_msgs`, `_kn`.
- **Decision precision.** The scalar daily ratings, receipt comparisons and pricing
  use rational arithmetic or integer time units. Individual orbit contacts and
  regional capacity use floating point. Their resolution and tolerance rules below
  determine when a verdict is undetermined.
- **Invalid scenarios** raise `ScenarioError` before any computation. It is a `ValueError`
  with `.errors` (a list of `{code, path, message}`) and `.code`, `.path` and `.message`
  for the first entry. Codes:

  | code | meaning |
  |---|---|
  | `invalid_json` | not strict JSON |
  | `schema` | unknown or missing key, wrong type, unknown kind or schema |
  | `range` | outside the physical range a field can take |
  | `inconsistent` | fields that contradict each other |

  Paths look like `inputs.alternatives[0].walker.planes`.
- **The tested envelope.** A valid scenario outside the envelope the tests cover is not an
  error. It is a result with `status: "unsupported"`, described in the next section.
- **Internal faults.** An internal fault is a defect. Python raises `RuntimeError`, the
  command exits 1, and no result is returned.

## Envelope, header, refusals

```json
{"schema": "vecteur.constellation.scenario/1", "kind": "<kind>", "label": "<text>", "inputs": {…}}
```

Every result begins with the same header:

| key | value |
|---|---|
| `schema` | `"vecteur.constellation.result/1"` |
| `status` | `"computed"` or `"unsupported"` |
| `unsupported` | `[]`, or one `{code, path, reason}` per failed envelope check |
| `kind`, `label` | copied from the scenario |
| `input_sha256` | SHA-256 of the canonical scenario text: sorted keys, compact separators, UTF-8, no NaN. Key order and whitespace do not move it; any value does |
| `engine` | `{package, name, version, build {profile, target}, constants {mu_earth_km3_s2, earth_radius_km, j2, earth_rotation_rad_s}, conventions[]}` |
| `envelope` | `{checks: [{id, path, value, limit, rule, inside, note}]}`: every check the scenario was held to |

A computed result adds `basis` (`simulated`, `screening`, `geometry`, `simultaneous_terminal_gateway`, `probe` or
`measured_audit`), the kind's outputs, `assumptions[]` (what the model takes as given) and
`limits[]` (what the result is not evidence for).

A refusal carries only the header and `limits`. It is decided before any computation, and
every failed check is listed. Envelope checks:

| id | kinds | path | rule | why |
|---|---|---|---|---|
| `altitude_min` | any with a walker | `…walker.altitude_km` | ≥ 300 km | drag is not modelled; lower orbits decay within days |
| `altitude_max` | any with a walker | `…walker.altitude_km` | ≤ 2,000 km | tests and cross-checks cover low Earth orbits up to 2,000 km |
| `access_samples` | fleet service, coverage screen, capacity screen timing | `inputs.vessels`, `inputs.sites`, `inputs.timing` | ≤ 4×10⁸ | satellites × stations × span ÷ access step |
| `simulation_steps` | fleet service | `inputs.horizon_h` | ≤ 2×10⁹ | slots × (vessels + satellites) × modes × seeds, over the alternatives |
| `messages_per_run` | fleet service | `inputs.vessels` | ≤ 3×10⁶ | messages one simulated run generates |
| `random_check_waits` | coverage screen | `inputs.random_check` | ≤ 200,000 | brute-force waits of the random cross-check |
| `enumeration_without_expiry` | queue probe, `enumerate: true` | `inputs.expiry_min` | no expiry | the enumeration covers probes without expiry |
| `enumeration_slots` | queue probe | `inputs.slots_min` | ≥ 1 slot | |
| `enumeration_messages` | queue probe | `inputs.messages` | ≤ 7 | exhaustive schedules |
| `enumeration_schedules` | queue probe | `inputs.slots_min` | ≤ 5×10⁶ | slots to the power of messages |
| `audit_gap_only` | receipt audit | `inputs.promise.freshness_limit_min` | `null` | the audit judges gaps, not freshness |
| `audit_rows` | receipt audit | `inputs.records` or `inputs.maxima` | ≤ 2,000,000 | rows one audit reads |

An invalid input outranks a refusal: a scenario that is both invalid and outside the
envelope raises `ScenarioError`.

| kind | question | basis |
|---|---|---|
| `fleet_service` | Which architecture gives every simulated vessel a server receipt within the promise, in every mode, and why not? | `simulated` |
| `daily_capacity_screen` | Daily demand against a capacity bound to one selected source and basis, with timing, cost and a price sweep. | `screening` |
| `fleet_access` | Which contact gap governs a list of individual orbits? | `geometry` |
| `bent_pipe_access` | When can a terminal and a gateway see the same satellite? | `simultaneous_terminal_gateway` |
| `coverage_screen` | Next-pass wait, coverage and longest contact gap per site; footprint geometry; random cross-check. | `geometry` |
| `queue_probe` | Slot-level FIFO probe, with enumeration of every complete schedule. | `probe` |
| `receipt_audit` | Measured receipt logs, or confirmed maxima, judged per vessel and per required mode. | `measured_audit` |

## Shared objects

**`walker`.** Circular orbits only.

```text
{"pattern": "delta"|"star", "satellites" 1..600, "planes" (divides satellites),
 "phasing" 0..planes-1, "altitude_km" 100..40000 (tested 300..2000),
 "inclination_deg" 0..180, "raan0_deg" -360..360, "arg_lat0_deg" -360..360,
 "perturbation": "j2_secular"|"two_body"}
```

- Delta spreads the nodes over 360°, star over 180°.
- Slot `s` of plane `p` has argument of latitude `arg_lat0 + 360 s/S + 360 F p/T`.
- Satellite ids are `p{plane}s{slot}`, 1-based.

**`promise`.**

```text
{"max_gap_min" > 0, "comparison": "at_most"|"less_than",
 "edge_policy": "include_edges"|"interior_only"|"whole", "freshness_limit_min": num|null}
```

- `whole` counts every gap that touches the window from receipt to receipt, with the receipts
  outside it. Give the simulation time before and after the window. An edge that no receipt
  closes is open: the vessel fails when the silence already breaches the limit, and is
  `undetermined` otherwise. `open_edges` says which edge.
- `include_edges` counts both window boundaries as receipts. It cuts a gap that crosses one,
  so it can clear a vessel whose real gap is too long.
- `interior_only` ignores an edge while that edge is within the limit. An edge that already
  breaches the limit proves a breach: it governs and fails the vessel, with
  `edge_breach: true`. A vessel with no receipt in a window longer than the limit
  therefore fails. Otherwise fewer than 2 receipts leave it `undetermined`.
- `freshness_limit_min`: a receipt older than this when it arrives is not an update.
- Margin = `max_gap_min` − governing gap.
- In `fleet_service`, time is slotted, so a gap is known only to within about one slot,
  provided every pass lasts at least one slot. A vessel whose margin is smaller than one
  slot is `undetermined`, never met or failed. Its margin is still reported.
- `short_windows` counts the passes shorter than one slot. Such a pass is used for a whole
  slot when it contains a slot midpoint, and missed otherwise. A non-zero count is stated in
  `limits`.

**`cost`.** Illustrative, never a quote.

```text
{"build_per_satellite_eur", "launch_per_plane_eur", "plane_packages": [{"planes", "price_eur"}]}
```

Launch is the cheaper of per-plane pricing and a package for exactly the fleet's plane
count. The ground segment is not modelled.

## kind = fleet_service

Inputs, all required:

```text
question             str
horizon_h            num (0, 336]; a whole number of slots
slot_s               int 1..60
access_step_s        num [1, 120]       base step of the certified access search
measurement_window_h [start, end]       0 <= start < end <= horizon_h (warm-up before start)
seeds                [int] 1..8 distinct   counter-based loss draws (common random numbers)
promise              promise
alternatives         [{name, walker, payload, gateways: [gateway id], cost|null}] 1..8
  payload            {"mode": "store_and_forward", "buffer_msgs", "overflow": "drop_oldest"|"reject_new"}
                     | {"mode": "bent_pipe"}
vessels              [{id, lat_deg, lon_deg, motion, report_phase_s}] 1..5000
  motion             {"kind": "stationary"} | {"kind": "great_circle", "course_deg" 0..360, "speed_kn" 0..40}
  report_phase_s     whole slots, < report interval
terminal             {elevation_mask_deg 0..60, report_interval_s (whole slots), buffer_msgs,
                      overflow "drop_oldest"|"drop_newest", tx_per_slot, initial_backlog_msgs 0..buffer}
gateways             [{id, lat_deg, lon_deg, elevation_mask_deg, antennas 1..64}] 0..64
uplink               {rating_msgs_per_sat_per_day, rating_basis "gross"|"net", cohort_share (0,1],
                      loss_probability 0..0.4, ack_loss_probability 0..0.4, max_attempts 1..20, retry_backoff_s}
downlink             {rate_msgs_per_s (per antenna-satellite pair), loss_probability, ack_loss_probability,
                      max_attempts, retry_backoff_s}
ground_latency_s     num [0, 600]
modes                [{name, failed_satellites: [sat id], unavailable_gateways: [gateway id]}] 1..4
outputs              {per_vessel bool, per_satellite bool, ground_track {start_min, end_min, step_s}|null,
                      timeline_vessels [id] 0..100 unique, queue_trace_vessel id|null}
```

A ground track is limited to 300,000 points; more is a `range` error.

**Capacity and loss.**

- `cohort_share` is the fraction of each satellite's uplink rating available to the
  simulated vessels, that is 1 − background utilisation. Proportional sharing (simulated ÷
  total vessels) is pessimistic for small samples, because capacity is quantised per
  satellite.
- `net` requires both uplink loss probabilities to be 0, so loss is never applied twice.
- A store-and-forward or bent-pipe alternative with no available gateway in a mode is
  `unavailable`, never a zero gap.

**Slot order.** Within a slot `[t, t+slot)`:

1. The order is arrivals, uplink, downlink, receipt.
2. A link is usable when its window contains the slot midpoint.
3. Served messages are stamped `t+slot`, and a receipt adds the ground latency.

**Routing.**

- A terminal sends its oldest ready message to the visible working satellite that has the
  longest remaining pass and still has capacity.
- A satellite takes the free gateway antenna with the longest remaining pass, oldest
  head-of-line first.
- Bent pipe needs the vessel and the gateway in view of the same satellite in the same slot,
  and applies both links' losses.

Result:

```text
answer {question, promise_text, meets[], smallest_meeting|null, cheapest_meeting|null, verdict,
        why[{alternative, summary, modes[str]}], not_evidence_for[]}
alternatives[] {name, walker, payload, gateways[], cost {build_eur, launch_eur, launch_basis, total_eur, label}|null,
  meets_all_modes, unresolved_touches, short_windows,
  modes[] {mode, verdict "meets"|"fails"|"undetermined"|"unavailable", reason? (unavailable),
    failed_satellites[], unavailable_gateways[], seeds_failing, seeds_undetermined,
    runs[] {seed,
      counts {generated, initial_backlog, delivered_unique, duplicate_receipts,
              dropped {terminal_overflow, uplink_retry_exhausted, satellite_overflow, downlink_retry_exhausted},
              pending {terminal, satellite}, conserved},
      fleet {vessels_total, vessels_meeting, vessels_failing, vessels_undetermined, max_gap_min,
             open_edges {start, end} (vessels)|null,
             limiting_vessel, limiting_gap {from_min, to_min, length_min, cause}, limiting_reason,
             gap_min {p50,p95,p99,max,count}, latency_min {p50,p95,p99,max,count}, age_peak_min,
             time_out_of_promise_fraction, worst_margin_min},
      vessels[]|null {id, receipts, max_gap_min, interior_max_gap_min, leading_edge_min, trailing_edge_min,
                      edge_breach, open_edges {start, end}|null, margin_min, status, latency_min{…}, access {coverage_fraction, p95_wait_min,
                      max_wait_min, censored}, dropped, pending},
      satellites[]|null {id, failed, uplink {contact_s, capacity_msgs, attempts, successes, busy_slots},
                         downlink {contact_s, capacity_msgs, assigned_capacity_msgs, attempts, successes},
                         buffer_peak, buffer_end},
      gateways[] {id, state "in_service"|"not_in_alternative"|"unavailable_in_mode", contact_s, busy_slots, received}},
    visual (first seed) {receipt_timeline[{vessel, messages[{generated_min, uplinked_min, downlinked_min,
             received_min, fate, backlog, counted}], governing, status}], queue_trace|null}}
  visual {ground_track|null {start_min, end_min, step_s, satellites[{id, points[[t_min, lat, lon]]}]},
          vessels[{id, points}], gateways[{id, lat_deg, lon_deg}],
          access_timeline[{vessel, windows[[sat, start_min, end_min]]}], gateway_passes[{gateway, windows}]}}
assumptions[], limits[], evidence_needed[]
```

**`cause`.**

```text
{kind "interior"|"leading_edge"|"trailing_edge", next_report {journey}|null,
 decomposition_min {until_next_report, terminal_queue, on_board|relay, ground}|null,
 decomposition_closes_gap, closing_message|null, vessel_longest_no_satellite_min,
 vessel_in_view_min, generated_in_gap, delivered_after_gap, dropped_in_gap{reason: n},
 pending_in_gap, dominant}
```

When `decomposition_closes_gap` is true, the four parts sum exactly to the gap. Times are
minutes since t = 0.

**Reading the result.**

- `unresolved_touches` counts the intervals the certified access search could not resolve.
  Each could hide at most a grazing pass, or a dropout shorter than 1 ms. A non-zero count
  is also stated in `limits`.
- "Every seed" means the N seeds simulated. It is a sample, not a probability bound.
- `gap_min` holds each gap once. A vessel with no receipt in the window has one gap.
- `time_out_of_promise_fraction` is the share of the window, over all vessels, spent beyond the
  limit since the last receipt.
- `age_peak_min` is the largest age of the freshest report received, over the window and all
  vessels. Before a first receipt it counts from t = 0, which is a lower bound.

## kind = daily_capacity_screen

```text
inputs  {vessels int, report_interval_min int (divides 1440), loss_percent 0..40|null,
         capacity_sources [{id, msgs_per_sat_per_day, basis "gross"|"net"|"unknown", locator}] 0..8,
         selected_source id|null, margin_comparison "inclusive"|"strict",
         options [{satellites, planes|null, walker|null}] 1..16,
         timing {elevation_mask_deg, latitudes_deg[], longitude_deg, horizon_h, sample_step_s,
                 access_step_s, wait_quantile, wait_limit_min, comparison}|null,
         cost|null, package_price_sweep {planes, prices_eur[]}|null}
result  demand {exact, value, unit, formula}, loss_percent (exact text)|null,
        binding {status "bound"|"blocked", source, basis, locator?, method, per_satellite_per_day?, reason, conflicts[]},
        timing, options[] {satellites, planes, phasing, capacity{exact,value}|null, margin{exact,value}|null,
          capacity_ok|null, timing {walker, per_latitude[{lat_deg, wait_exact_min, wait_sampled_min}],
          worst_latitude_deg, worst_exact_min, worst_sampled_min, ok, unresolved_touches}|null,
          timing_status "meets"|"fails"|"undetermined"|"no_timing_case"|"no_timing_input",
          meets|null, meets_reason, cost|null},
        smallest_meeting {satellites, planes}|null,
        cost_threshold {rows[{price_eur, target, reference, cheaper}], crossover_price_eur, statement, assumption}|null,
        excludes[], assumptions[], limits[]
```

**Binding rules.** The binding is `blocked`, and no price sweep is run, when:

- no source is selected (the conflicting definitions are named);
- the basis is `unknown`;
- the basis is `gross` and `loss_percent` is missing (the loss basis is omitted);
- the basis is `net` and `loss_percent` is given (loss counted twice, or an extrapolation).

**Results.**

- Gross capacity = satellites × rating × (1 − loss/100), computed exactly.
- Timing `ok` is null when the exact and the sampled quantile straddle the limit.
- `meets` is null when capacity clears but timing is absent or undetermined.

### Regional form of daily_capacity_screen

Use `example regional_capacity`. Presence of `regions`, even null, selects this form.
The scalar rating, timing, cost, option and extra loss fields are invalid here.

```text
inputs  {report_interval_min int (divides 1440), loss_target 0.1,
         capacity_sources [{id, basis "assumed_waveform", locator,
                            airtime_s 0.001..60, signal_width_hz 1..1e8,
                            replicas int 1..2, decoder_gain int 1..2}] exactly one,
         selected_source id (equal to the source id),
         regions [{id, vessels int 0..1e8}] 1..64,
         modes [{name, regions [{region, usable_band_hz 1..1e10,
                                 independent_beams int 1..1000, covered_fraction 0..1}]}] 1..4}
```

Each mode names every region once in the declared order. The bands are available
after Doppler and oscillator guards. Require at least 20 signal widths. A positive
covered fraction must supply at least 51 airtimes per replica per day. Other loss
targets in the syntactic range 1e-6 to 0.5 are unsupported. All counted beams are
present throughout the covered time. They serve equal, disjoint shares of terminals.
Nonzero coverage requires a whole number of terminals per beam. For uneven loads,
declare separate regions.
Two satellites that hear the same terminals count as one resource.

Every report sends one or two replicas in separate frames during coverage. Each
redraws a uniform start time over at least 50 airtimes followed by one guard
airtime, an independent carrier and a decoder layer. For occupied band B and
signal width W, carrier centres span B−W. The probability of frequency overlap is
p = x(2−x) for x = W/(B−W). Treat overlapping starts as Poisson at that mean rate,
with independent replica hits. At 10% contention loss the offered reports per
second per beam are −ln(1−0.1^(1/n)) × gain / (2 × airtime × p × n), for n
replicas. Independent decoder layers are assumed. No further loss is applied.

`binding` identifies the source, locator and formula. Each mode and region returns
the selected and single-layer verdicts. The worst governs. The absolute regional
margin is in offered messages per day. Within 1e-9 of nonzero demand in relative
terms the equation is numerically undetermined. Zero demand meets even without
coverage. Correlated hits, unequal beams, pass-start bursts, link loss and
differential Doppler can change actual results. Check narrow margins by packet
simulation. This calculation cannot clear delivery.

## kind = coverage_screen

```text
inputs  {constellations [{name, walker}] 1..8, elevation_mask_deg, sites [{id, lat_deg, lon_deg}] 1..2000,
         horizon_h, sample_step_s, access_step_s, wait_quantile, wait_limit_min, comparison,
         random_check {samples 10..5000, seed, confidence}|null, list_windows bool}
result  criterion, constellations[] {name, walker, period_min,
         footprint {earth_central_half_angle_deg, nadir_half_angle_deg, field_of_view_full_deg,
                    ground_radius_km, slant_range_km},
         sites[] {id, lat_deg, lon_deg, coverage_fraction, mean_in_view, wait_quantile_exact_min,
                  wait_quantile_sampled_min, max_gap_min, passes, censored, windows[{sat, start_s, end_s}]|null},
         worst_site, worst_wait_exact_min, worst_wait_sampled_min, worst_gap_site, worst_gap_min, ok,
         unresolved_touches, windows_truncated,
         random_check {method, samples_per_site, seed, confidence, inconsistent_sites,
                       expected_inconsistent_by_chance, reading,
                       sites[{id, random_quantile_min, interval_min [lo, hi], fixed_longitude_exact_min,
                              difference_min, consistent, censored_samples}]}|null},
        assumptions[], limits[]
```

- `max_gap_min` is the longest contact gap, a geometric quantity. It is not an end-to-end
  service gap.
- The random check's interval is a distribution-free (order-statistic) confidence interval.

## kind = queue_probe

```text
inputs  {messages [{id, ready_min}], initial_backlog [{id, ready_min}], buffer_capacity, overflow
         "drop_newest"|"drop_oldest", slots_min [num] (non-decreasing; equal = independent slots),
         slot_capacity, transit_min, expiry_min|null, window_min [start, end], promise, enumerate bool}
result  receipts[{id, ready_min, served_min, slot_index, receipt_min, latency_min, counted_as_update}],
        dropped[{id, reason, at_min}], pending[id], counts {messages, initial_backlog, delivered, dropped,
        pending, conserved}, gaps {receipts_in_window, governing, interior_max_min, leading_edge, trailing_edge,
        edge_breach, open_edges {start, end}|null}, max_gap_min, max_latency_min, margin_min, margin_exact, verdict, trace[{t_min, event, id, queue}],
        enumeration {method, complete_feasible_schedules, schedules_meeting_promise,
                     min_achievable_max_gap_min, fifo_result_is_feasible, enumerated_fifo_schedules,
                     fifo_matches_enumerated_fifo, reading}|null,
        assumptions[], limits[]
```

- Times have micro-minute resolution.
- `verdict` is `meets`, `fails` or `undetermined`. The top-level `status` belongs to the
  header.
- The enumeration is a second algorithm in this package. It is not independent evidence.

## kind = receipt_audit

```text
inputs  {receiver_clock str, message_identity str, source_locator str, logging_complete bool,
         window_min [start, end], required_vessels [id] 1..100000, required_modes [str] 1..8,
         promise (freshness_limit_min must be null), records [{vessel, mode, message_id, receipt_min}]|null,
         maxima [{vessel, mode, max_gap_min}]|null, report "all_pairs"|"exceptions_only"}
result  source "records"|"maxima", promise_text, evidence {receiver_clock, message_identity, source_locator,
        logging_complete, missing[], duplicate_rule, edge_policy},
        coverage {required_pairs, observed_required_pairs, missing_count, missing[<=200], duplicated[<=200],
                  duplicated_count, unexpected[<=200], unexpected_count},
        per[] {vessel, mode, receipts|readings, duplicates?, observed_max_gap_min, governing, edge_breach, open_edges, …,
               status, margin_min, margin_exact, reason},
        overall {status "meets"|"fails"|"undetermined", margin_min|null, margin_exact|null, reason,
                 failing_pairs, undetermined_pairs, limiting {vessel, mode}|null},
        assumptions[], limits[]
```

**Evidence rules.**

- Exactly one of `records` and `maxima` is given.
- To reach a decision, records need a clock, a message identity, a source locator and
  complete logging. Without them, pairs are `undetermined` and the observed values are
  still reported.
- A repeated `message_id` is a retry or a duplicate: the first receipt counts. Duplicate
  maxima for one pair cannot clear it.

**Overall decision.**

- A valid breach fails the fleet, even when coverage is incomplete. The exact overall margin
  is then withheld.
- A required pair with no record is `undetermined` unless the evidence is complete and the
  window alone breaches the limit. A complete log then proves the pair silent: it fails,
  with `receipts: 0` and `edge_breach: true`, and stays listed in `coverage.missing`.
- Under `interior_only`, a pair whose records prove a silent edge longer than the limit
  fails.

## Differences from the shared contract

- `errors` holds the first problem the core finds, not every problem in the scenario. It is
  a list, so a later version can return more without changing the shape.
- A computed result carries `basis`, in addition to the shared header.
- A ground track larger than its point limit is a `range` error, not an envelope refusal.
  It limits an output the caller asked for, not the model's tested scope.

## Changes in 0.4.0

- The edge policy `whole` is new. It counts each gap from receipt to receipt, also beyond the
  window, and `open_edges` names an edge that no receipt closes.
- `include_edges` works as before. This page called it conservative, and it is not: it cuts a
  gap that crosses the window, so it can clear a vessel whose real gap is too long.
- Three results were wrong in 0.3.0:
  - A vessel with no receipt in the window had its silence counted twice, in `gap_min` and in
    `time_out_of_promise_fraction`, which could pass 1.
  - `age_peak_min` left out the time before a first receipt. It was null for a fleet that
    heard nothing.
  - The `reading` of a queue probe could say that the promise is met under an `undetermined`
    verdict, or that no schedule exists next to a count of schedules.
- The search for contacts skips the steps where none can begin or end, and the simulation the
  vessels and satellites with nothing to send. A service simulation gives the same receipts
  in a quarter to a half less processor time.

## Individual orbits

```python
import vecteur_constellation as vc

case = vc.example("fleet_access")
nominal, *losses = vc.simulate(case)["modes"]
case["kind"] = "bent_pipe_access"
case["inputs"].update(gateways=[dict(id="Port", lat_deg=54, lon_deg=8)],
                      degraded_max_gap_s=36_000)
case["inputs"]["failures"].append({"gateway": "Port"})
modes = vc.simulate(case)["modes"]
no_relay = modes[-1]
north = next(site for site in modes[0]["sites"] if site["id"] == "North")
start_s, end_s = north["interval_s"]
print(start_s, end_s, north["max_gap_s"])
```

All inputs below are required. The orbit records are synthetic in the bundled example.
Each station has a distinct `id`, `lat_deg` and east-positive `lon_deg`.

| Input | Meaning |
|---|---|
| `start_utc`, `horizon_h` | Common whole-second UTC start in YYYY-MM-DDTHH:MM:SSZ and 0.25 to 72 hours |
| `satellites` | 1–128 records, each with a nonempty `plane`, `theory` equal to SGP4 and two TLE strings `line1` and `line2`. Distinct satellite numbers. Each epoch is at most 24 h before start |
| `sites`, `mask_deg` | 1–32 stationary terminals, common mask 0–60° at both ends |
| `max_gap_s`, `resolution_s` | Upper limit from 0 to 1,000,000 seconds and symmetric decision band from 0.1 to 3,600 seconds |
| `failures` | Up to 64 single losses, each naming one `plane`, integer `satellite` number or, on a relay, `gateway`. Each mode starts at nominal |
| `list_windows` | Boolean. True includes the raw geometric intervals per satellite and terminal or gateway |
| Relay only, `gateways`, `degraded_max_gap_s` | 1–16 designated gateways usable by every listed terminal and the gap limit after a loss. Call separately for distinct allocations. Missing gateway evidence cannot clear the screen |

Type 0 mean elements only, 13–15.5 revolutions/day, eccentricity at most 0.005 and
absolute B* at most 0.001. Propagate with SGP4 in AFSPC compatibility mode and WGS72,
rotate TEME by GMST with UT1 equal to UTC, and use fixed spherical stations at radius
6378.137 km. No polar motion. At most two million site, satellite and sample combinations.
The numerical search assumes a minimum slant range of 300 km, relative speed at most
10 km/s and acceleration at most 0.02 km/s². Parity on these examples is conditional
on those bounds. Orbit uncertainty and real-world availability are unquantified.

For one terminal, find its `id` in the mode’s `sites` array. The row gives
`max_gap_s` in seconds and `interval_s` as the start and end in seconds from
opening. Both are present even with `list_windows` set to false. The mode’s own
`max_gap_s` is the maximum across terminals. On a tie, `limiting_site` names
the first tied terminal in input order.

Each mode gives its worst `max_gap_s`, `interval_s` from opening, `limiting_site`,
`limit_s`, `margin_s`, `verdict`, `unresolved` and `reason`. Overlaps count once.
Include gaps at both clipped edges. A possible grazing pass or a margin inside the
decision band gives `undetermined` and a null margin. Each site reports time covered,
mean positive gap (zero for continuous coverage), mean and 95th percentile wait to the
next acquisition capped at closing, and mean time between union starts after opening
(null with fewer than two). No delivery or throughput follows from a contact alone.
