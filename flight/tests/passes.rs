use super::*;
use crate::ground::places;
use crate::orbit::{Elements, Model};
use crate::sky::RADIUS;
use serde_json::json;

/// Every sample of a survey, none left out, gives the same windows to the last bit: on low and high orbits, for wide and narrow views.
#[test]
fn what_is_left_out_holds_no_pass() {
    let epoch = Epoch::parse("2028-03-20", "epoch").unwrap();
    let rows = [json!([0, 0]), json!([52, 13]), json!([-75, 170]), json!([88, -40]), json!([-30, -60])];
    let (_, spots) = places(Earth::Wgs84, &rows, "places").unwrap();
    let (span, step, mut seen) = ([0.0, 3.0 * 86400.0], 40.0, 0);
    for (n, km) in [300.0, 550.0, 1200.0, 8000.0, 20200.0, 35786.0].into_iter().enumerate() {
        for tilt in [0.0_f64, 28.5, 63.4, 97.8, 150.0] {
            let at = Elements { a: RADIUS + km, e: 0.0, i: tilt.to_radians(), node: 0.7 * n as f64, perigee: 0.0, anomaly: 0.3 * tilt };
            let fleet = [Path::mean(at, at.rates(Model::J2), &epoch)];
            for (mask, look) in [(0.0, None), (-5.0, None), (40.0, None), (0.0, Some(2.0)), (5.0, Some(35.0)), (0.0, Some(80.0))] {
                let sight = Sight::new(mask, 0.0, look).unwrap();
                let all: Vec<Seen> = spots.iter().map(|&p| (p, sight)).collect();
                for (place, found) in spots.iter().zip(&scan(&fleet, &all, span, step)[0]) {
                    let margin = |t: f64| sight.margin(place, fleet[0].ecef(t));
                    let count = (span[1] / step) as usize;
                    let samples: Vec<f64> = fleet[0].way(0.0, step, count).into_iter().map(|r| sight.margin(place, r)).collect();
                    assert_eq!(*found, windows(0.0, step, &samples, margin), "{km} km, {tilt} deg, mask {mask}, look {look:?}");
                    seen += found.len();
                }
            }
        }
    }
    assert!(seen > 3000, "{seen}");
}

/// Stepped along by products, a satellite is where its path says.
#[test]
fn a_way_by_products_is_the_way_by_sines() {
    let at = Elements { a: RADIUS + 550.0, e: 0.0, i: 1.7, node: 2.0, perigee: 0.4, anomaly: 1.0 };
    let path = Path::mean(at, at.rates(Model::J2), &Epoch::parse("2028-03-20", "epoch").unwrap());
    for (k, r) in path.way(-5e5, 40.0, 20_000).into_iter().enumerate() {
        assert!(norm(plus(r, -1.0, path.ecef(-5e5 + 40.0 * k as f64))) < 1e-8);
    }
}
