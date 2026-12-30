use super::*;

#[test]
fn the_pull_is_the_slope_of_the_energy() {
    let r = [4_100.0, -3_900.0, 4_300.0];
    let a = gravity(r);
    for k in 0..3 {
        let (mut up, mut down) = (r, r);
        up[k] += 0.05;
        down[k] -= 0.05;
        let slope = (energy(up, [0.0; 3]) - energy(down, [0.0; 3])) / 0.1;
        assert!((slope + a[k]).abs() < 1e-11, "{slope} {}", a[k]);
    }
}

#[test]
fn mean_elements_give_the_period_that_the_integration_shows() {
    // Only an energy right to the second order keeps the quick model beside the path for 300 orbits: 100 m of 13 million km.
    let at = Elements { a: RADIUS + 700.0, e: 0.0, i: 1.1, node: 0.3, perigee: 0.0, anomaly: 0.7 };
    let epoch = Epoch::parse("2027-03-21", "epoch").unwrap();
    let end = 300.0 * TAU / at.rates(Model::J4).u();
    let table = integrate(&at, &Forces::default(), &epoch, end + 7_000.0).unwrap();
    let path = crate::orbit::Path::mean(at, at.rates(Model::J4), &epoch);
    let ahead = |t: f64| {
        let (r, v) = table.at(t);
        dot(plus(path.eci(t), -1.0, r), v) / norm(v)
    };
    let mean = |from: f64| (0..64).map(|k| ahead(from + f64::from(k) * end / 300.0 / 64.0)).sum::<f64>() / 64.0;
    assert!((mean(end) - mean(0.0)).abs() < 0.3, "{} {}", mean(0.0), mean(end));
}
