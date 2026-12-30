use super::*;

#[test]
fn a_thin_series_keeps_every_turn_and_stays_close() {
    let wave = |t: f64| (t / 7.0).sin() + 0.3 * (t / 3.0).cos();
    let mut trace = Trace::new(0.0, wave(0.0), 0.01);
    (1..=4000).for_each(|k| trace.push(f64::from(k) * 0.1, wave(f64::from(k) * 0.1)));
    let kept: Vec<[f64; 2]> = serde_json::from_value(trace.done()).unwrap();
    assert!(kept.len() < 700 && kept[kept.len() - 1][0] > 399.9);
    for k in 1..4000 {
        let t = f64::from(k) * 0.1;
        let j = kept.partition_point(|p| p[0] < t - 1e-9).max(1);
        let ([a, x], [b, y]) = (kept[j - 1], kept[j]);
        assert!((x + (y - x) * (t - a) / (b - a) - wave(t)).abs() < 0.021);
        let [before, here, after] = [t - 0.1, t, t + 0.1].map(wave);
        if (here - before) * (after - here) < 0.0 {
            assert!(kept.iter().any(|p| (p[0] - t).abs() < 1e-9), "the turn at {t} is gone");
        }
    }
}
