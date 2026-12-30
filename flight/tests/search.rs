use super::*;

#[test]
fn the_numbers_do_not_depend_on_the_threads() {
    let work = |k: usize| (0..200).fold(k as f64, |x, j| (x + f64::from(j)).sin());
    let alone = shared(1, 500, work);
    for threads in [2, 3, 8, 64] {
        assert_eq!(
            shared(threads, 500, work).iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            alone.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
    }
    assert!(shared(8, 0, work).is_empty());
}

#[test]
fn a_span_shorter_than_the_step_is_found() {
    // Above zero for 0.4 s in each 100 s, between samples 30 s apart, then the same as a break.
    let edge = (0.2_f64 * std::f64::consts::TAU / 100.0).cos();
    let f = |t: f64| ((t - 47.0) * std::f64::consts::TAU / 100.0).cos() - edge;
    let samples: Vec<f64> = (0..=40).map(|k| f(f64::from(k) * 30.0)).collect();
    let found = windows(0.0, 30.0, &samples, f);
    assert_eq!(found.len(), 12);
    for (k, s) in found.iter().enumerate() {
        assert!((s[0] - (46.8 + 100.0 * k as f64)).abs() < EDGE && (s[1] - (47.2 + 100.0 * k as f64)).abs() < EDGE, "{s:?}");
    }
    let turned: Vec<f64> = samples.iter().map(|x| -x).collect();
    assert_eq!(windows(0.0, 30.0, &turned, |t| -f(t)).len(), 13);
}

#[test]
fn spans_join_and_leave_the_rest() {
    let joined = union(vec![[5.0, 7.0], [0.0, 2.0], [1.0, 3.0]]);
    assert_eq!(joined, vec![[0.0, 3.0], [5.0, 7.0]]);
    assert_eq!(rest([0.0, 10.0], &joined), vec![[3.0, 5.0], [7.0, 10.0]]);
    assert_eq!(minus(&joined, &[[1.0, 2.0], [2.5, 6.0], [9.0, 9.5]]), vec![[0.0, 1.0], [2.0, 2.5], [6.0, 7.0]]);
    assert_eq!(both(&joined, &[[2.0, 6.0]]), vec![[2.0, 3.0], [5.0, 6.0]]);
}
