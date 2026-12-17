//! Reproduce a fleet from individual element sets. All failures filter the same
//! contacts. The interval is closed at both study boundaries, with no lookahead.
use crate::access::{certified_windows, grid, Bounds, Contact, Span, Window};
use crate::constants::{EARTH_RADIUS_KM, SECONDS_PER_DAY};
use crate::coverage::{union, wait_summary};
use crate::coverage_screen::{point, PointIn};
use crate::error::{Checked, Code, Envelope, InputError};
use crate::input::{field, keys, list, unique, within};
use serde::Deserialize;
use serde_json::{json, Value};
use sgp4::{chrono::NaiveDateTime, Constants, Elements, MinutesSinceEpoch};
use std::cell::Cell;
use std::collections::BTreeSet;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    plane: String,
    theory: String,
    line1: String,
    line2: String,
}

#[derive(Debug)]
struct Track {
    number: u64,
    plane: String,
    orbit: Constants,
    offset_min: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Loss {
    Plane(String),
    Satellite(u64),
    Gateway(String),
}

impl Loss {
    fn removes(&self, track: &Track) -> bool {
        match self {
            Self::Plane(p) => *p == track.plane,
            Self::Gateway(_) => false,
            Self::Satellite(id) => *id == track.number,
        }
    }

    fn name(&self) -> String {
        match self {
            Self::Gateway(g) => format!("gateway:{g}"),
            Self::Plane(p) => format!("plane:{p}"),
            Self::Satellite(id) => format!("satellite:{id}"),
        }
    }
}

fn tracks(records: Vec<Record>, start: NaiveDateTime, env: &mut Envelope) -> Checked<Vec<Track>> {
    let mut ids = BTreeSet::new();
    let mut tracks = Vec::new();
    for (i, r) in records.into_iter().enumerate() {
        let path = format!("inputs.satellites[{i}]");
        let bad = |msg: &str| InputError::new(Code::Schema, &path, msg);
        if r.plane.trim().is_empty() || r.plane.trim() != r.plane || r.plane.len() > 64 || r.theory != "SGP4" {
            return Err(bad("supply a plane and SGP4 mean elements in TLE format"));
        }
        let e = Elements::from_tle(None, r.line1.as_bytes(), r.line2.as_bytes()).map_err(|_| bad("invalid TLE record or checksum"))?;
        if !ids.insert(e.norad_id) {
            return Err(bad("duplicate satellite number"));
        }
        let offset_min = e.datetime_to_minutes_since_epoch(&start).map_err(|_| bad("invalid epoch"))?.0;
        env.require("tle_age", &path, (0.0..=1440.0).contains(&offset_min), "the element epoch must be within 24 hours before start");
        env.require(
            "tle_orbit",
            &path,
            e.ephemeris_type == 0
                && (13.0..=15.5).contains(&e.mean_motion)
                && e.eccentricity <= 0.005
                && e.drag_term.abs() <= 0.001
                && (0.0..=180.0).contains(&e.inclination)
                && [e.right_ascension, e.argument_of_perigee, e.mean_anomaly].iter().all(|v| (0.0..360.0).contains(v)),
            "type 0 near-circular LEO, 13 to 15.5 rev/day, eccentricity <= 0.005 and |B*| <= 0.001",
        );
        let orbit = Constants::from_elements_afspc_compatibility_mode(&e).map_err(|_| bad("invalid SGP4 elements"))?;
        tracks.push(Track { number: e.norad_id, plane: r.plane, orbit, offset_min });
    }
    Ok(tracks)
}

type Vector = [f64; 3];

fn norm([x, y, z]: Vector) -> f64 {
    (x * x + y * y + z * z).sqrt()
}

impl Track {
    fn position(&self, epoch: f64, seconds: f64) -> Option<Vector> {
        let p = self.orbit.propagate_afspc_compatibility_mode(MinutesSinceEpoch(self.offset_min + seconds / 60.0)).ok()?;
        if !(EARTH_RADIUS_KM + 300.0..=EARTH_RADIUS_KM + 1500.0).contains(&norm(p.position)) || !(0.0..=8.5).contains(&norm(p.velocity)) {
            return None;
        }
        let (s, c) = sgp4::iau_epoch_to_sidereal_time(epoch + seconds / (365.25 * SECONDS_PER_DAY)).sin_cos();
        let [x, y, z] = p.position;
        Some([c * x + s * y, c * y - s * x, z])
    }
}

// Projection on the station vertical minus range times sin(mask), in km.
// In this near-circular envelope allow 10 km/s Earth-fixed and 0.02 km/s²
// including rotation and periodic terms. With range >=300 km the search uses
// |f'| <= 2v, |f''| <= 2a + v²/range. Conditional numerical bounds only.
fn height(r: Vector, up: Vector) -> (f64, f64) {
    let delta: Vector = std::array::from_fn(|i| r[i] - EARTH_RADIUS_KM * up[i]);
    (delta[0] * up[0] + delta[1] * up[1] + delta[2] * up[2], norm(delta))
}

fn passes(track: &Track, epoch: f64, times: &[f64], positions: &[Vector], up: Vector, mask: f64) -> Checked<(Vec<Window>, bool)> {
    let samples: Vec<_> = positions.iter().map(|&r| height(r, up)).collect();
    let invalid = Cell::new(false);
    let search = |degrees: f64| {
        let sine = degrees.to_radians().sin();
        let at = |t| {
            let Some(r) = track.position(epoch, t) else {
                invalid.set(true);
                return -1.0;
            };
            let (h, d) = height(r, up);
            h - d * sine
        };
        let values: Vec<_> = samples.iter().map(|(h, d)| h - d * sine).collect();
        certified_windows(&at, times, &values, Bounds { slope: 20.0, curvature: 0.4 })
    };
    let (windows, n) = search(mask);
    let mut uncertain = n > 0;
    for offset in [-1e-5, 1e-5] {
        let (side, touches) = search(mask + offset);
        uncertain |=
            touches > 0 || side.len() != windows.len() || side.iter().zip(&windows).any(|(a, b)| a.end < b.start || b.end < a.start);
    }
    if invalid.get() {
        return Err(propagation_error());
    }
    Ok((windows, uncertain))
}

fn propagation_error() -> InputError {
    InputError::new(Code::Range, "inputs.satellites", "propagation left the near-circular LEO envelope")
}

fn statistics(merged: &[Window], horizon: f64) -> (Window, Value) {
    let mut gaps = Vec::new();
    let mut cursor = 0.0;
    for w in merged {
        if w.start > cursor {
            gaps.push(Window { start: cursor, end: w.start });
        }
        cursor = w.end;
    }
    if cursor < horizon {
        gaps.push(Window { start: cursor, end: horizon });
    }
    let mut worst = Window { start: 0.0, end: 0.0 };
    for &w in &gaps {
        if w.duration() > worst.duration() {
            worst = w;
        }
    }
    let summary = wait_summary(merged, 0.0, horizon, horizon, 0.95);
    let starts: Vec<_> = merged.iter().filter(|w| w.start > 0.0).map(|w| w.start).collect();
    let revisit = (starts.len() > 1).then(|| (starts[starts.len() - 1] - starts[0]) / (starts.len() - 1) as f64);
    let total: f64 = gaps.iter().map(|g| g.duration()).sum();
    let mean_wait = gaps.iter().map(|g| g.duration().powi(2)).sum::<f64>() / (2.0 * horizon);
    (
        worst,
        json!({"coverage_fraction":summary.coverage_fraction,"mean_gap_s":total/gaps.len().max(1) as f64,
        "mean_wait_s":mean_wait,"p95_wait_s":summary.quantile_s,"mean_revisit_s":revisit,
        "max_gap_s":worst.duration(),"interval_s":[worst.start,worst.end]}),
    )
}

// A terminal and a gateway must share the same spacecraft at the same time.
// Merge all eligible gateways per satellite before intersecting with its passes.
fn relay(contacts: &[Contact], links: &[Vec<Window>]) -> Vec<Window> {
    let mut spans = Vec::new();
    for c in contacts {
        let windows = &links[c.sat];
        let first = windows.partition_point(|g| g.end <= c.window.start);
        for g in windows[first..].iter().take_while(|g| g.start < c.window.end) {
            spans.push(Window { start: c.window.start.max(g.start), end: c.window.end.min(g.end) });
        }
    }
    spans.sort_by(|a, b| a.start.total_cmp(&b.start));
    union(spans)
}

/// A nominal mode and explicitly requested single failures. No delivery inference.
pub fn run(inputs: &Value, env: &mut Envelope, bent_pipe: bool) -> Checked<Value> {
    let p = "inputs";
    let mut expected =
        vec!["start_utc", "horizon_h", "mask_deg", "sites", "satellites", "max_gap_s", "resolution_s", "failures", "list_windows"];
    if bent_pipe {
        expected.extend(["gateways", "degraded_max_gap_s"]);
    }
    let o = keys(inputs, p, &expected)?;
    let date: String = field(o, "start_utc", p)?;
    let start = NaiveDateTime::parse_from_str(&date, "%Y-%m-%dT%H:%M:%SZ")
        .map_err(|_| InputError::new(Code::Schema, "inputs.start_utc", "expected UTC YYYY-MM-DDTHH:MM:SSZ"))?;
    let epoch = sgp4::julian_years_since_j2000(&start);
    let horizon = within("inputs.horizon_h", field(o, "horizon_h", p)?, 0.25, 72.0, "duration")? * 3600.0;
    let mask = within("inputs.mask_deg", field(o, "mask_deg", p)?, 0.0, 60.0, "mask")?;
    let limit = within("inputs.max_gap_s", field(o, "max_gap_s", p)?, 0.0, 1e6, "gap")?;
    let degraded =
        if bent_pipe { within("inputs.degraded_max_gap_s", field(o, "degraded_max_gap_s", p)?, 0.0, 1e6, "degraded gap")? } else { limit };
    let resolution = within("inputs.resolution_s", field(o, "resolution_s", p)?, 0.1, 3600.0, "resolution")?;
    let show: bool = field(o, "list_windows", p)?;
    let mut sites: Vec<PointIn> = list(o, "sites", p, 1, 32)?;
    let terminals = sites.len();
    if bent_pipe {
        sites.extend(list::<PointIn>(o, "gateways", p, 1, 16)?);
    }
    unique("inputs.sites", sites.iter().map(|s| s.id.as_str()))?;
    let tracks = tracks(list(o, "satellites", p, 1, 128)?, start, env)?;
    let failures: Vec<Loss> = list(o, "failures", p, 0, 64)?;
    let mut names = BTreeSet::new();
    for loss in &failures {
        let exists = match loss {
            Loss::Gateway(id) => sites[terminals..].iter().any(|g| g.id == *id),
            _ => tracks.iter().any(|t| loss.removes(t)),
        };
        if !names.insert(loss.name()) || !exists {
            return Err(InputError::new(Code::Inconsistent, "inputs.failures", "unknown or repeated failure"));
        }
    }
    let times = grid(Span { start: 0.0, end: horizon, step: 30.0 });
    env.at_most(
        "site_samples",
        "inputs.satellites",
        (times.len() * sites.len() * tracks.len()) as f64,
        2e6,
        "reduce the number of spacecraft, sites or hours",
    );
    let ups = sites
        .iter()
        .enumerate()
        .map(|(k, s)| {
            point(s, &if k < terminals { format!("inputs.sites[{k}]") } else { format!("inputs.gateways[{}]", k - terminals) })
                .map(|v| v.unit_ecef(0.0))
        })
        .collect::<Checked<Vec<_>>>()?;
    env.close()?;
    let mut contacts = vec![Vec::<Contact>::new(); sites.len()];
    let mut uncertain = BTreeSet::new();
    for (i, track) in tracks.iter().enumerate() {
        let positions = times.iter().map(|&t| track.position(epoch, t)).collect::<Option<Vec<_>>>().ok_or_else(propagation_error)?;
        for (k, &up) in ups.iter().enumerate() {
            let (windows, touch) = passes(track, epoch, &times, &positions, up, mask)?;
            if touch {
                uncertain.insert((k, i));
            }
            contacts[k].extend(windows.into_iter().map(|window| Contact { sat: i, window }));
        }
    }
    for rows in &mut contacts {
        rows.sort_by(|a, b| a.window.start.total_cmp(&b.window.start).then(a.sat.cmp(&b.sat)));
    }
    let mut modes = Vec::new();
    for loss in std::iter::once(None).chain(failures.iter().map(Some)) {
        let kept = |i: usize| !loss.is_some_and(|l| l.removes(&tracks[i]));
        let available = |k: usize| !matches!(loss,Some(Loss::Gateway(id)) if sites[k].id==*id);
        let unresolved = uncertain.iter().any(|&(k, i)| kept(i) && available(k));
        let mut links = vec![Vec::new(); tracks.len()];
        for (_, station) in contacts.iter().enumerate().skip(terminals).filter(|(k, _)| available(*k)) {
            for c in station.iter().filter(|c| kept(c.sat)) {
                links[c.sat].push(c.window);
            }
        }
        for windows in &mut links {
            windows.sort_by(|a, b| a.start.total_cmp(&b.start));
            *windows = union(windows.iter().copied());
        }
        let mut worst = Window { start: 0.0, end: 0.0 };
        let mut site = &sites[0].id;
        let mut rows = Vec::new();
        for (s, all) in sites[..terminals].iter().zip(&contacts) {
            let merged = if bent_pipe { relay(all, &links) } else { union(all.iter().filter(|c| kept(c.sat)).map(|c| c.window)) };
            let (gap, mut row) = statistics(&merged, horizon);
            row["id"] = json!(s.id);
            if gap.duration() > worst.duration() {
                worst = gap;
                site = &s.id;
            }
            rows.push(row);
        }
        let bound = if loss.is_some() { degraded } else { limit };
        let room = bound - worst.duration();
        let verdict = if unresolved || room.abs() <= resolution {
            "undetermined"
        } else if room < 0.0 {
            "fails"
        } else {
            "meets"
        };
        modes.push(json!({"mode":loss.map_or_else(||"nominal".to_owned(),Loss::name),"sites":rows,
            "limiting_site":site,"interval_s":[worst.start,worst.end],"max_gap_s":worst.duration(),"limit_s":bound,
            "unresolved":unresolved,"reason":if unresolved {Some("Possible grazing contact")} else if room.abs()<=resolution {Some("Inside the stated resolution")} else {None},"verdict":verdict,"margin_s":(verdict!="undetermined").then_some(room)}));
    }
    let windows = show.then(|| {
        contacts
            .iter()
            .zip(&sites)
            .flat_map(|(rows, site)| {
                rows.iter().map(|c| json!({"site":site.id,"satellite":tracks[c.sat].number,"start_s":c.window.start,"end_s":c.window.end}))
            })
            .collect::<Vec<_>>()
    });
    Ok(json!({"basis":if bent_pipe {"simultaneous_terminal_gateway"} else {"geometry"},"start_utc":date,"modes":modes,"windows":windows,
        "assumptions":["SGP4 AFSPC WGS72, TEME rotated by GMST, UT1 = UTC. Fixed spherical stations. No polar motion.",
            "Gaps and waits clipped to both study edges. Revisit is between union contact starts inside the study."],
        "limits":["Modelled contact only. No orbit uncertainty budget, delivery or field qualification. TLE age can reach 96 hours at the end.",
            "Only the named failures are tested. Near-mask contacts and margins inside resolution cannot settle the screen."]}))
}
