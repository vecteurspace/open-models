use super::*;

#[test]
fn a_place_goes_there_and_back() {
    for earth in [Earth::Wgs84, Earth::Sphere] {
        for (lat, height) in [(0.0, 0.0), (45.0, 500.0), (-89.999, 1.0), (90.0, 700.0), (12.0, 35_786.0)] {
            let [a, b, h] = earth.geodetic(Place::new(earth, [lat, 33.0], height).at);
            assert!((a.to_degrees() - lat).abs() < 1e-9 && (h - height).abs() < 1e-6, "{lat} {height}: {a} {h}");
            assert!((b.to_degrees() - 33.0).abs() < 1e-6 || lat > 89.9999);
        }
    }
}

#[test]
fn a_mask_and_a_look_angle_are_what_they_say() {
    let place = Place::new(Earth::Sphere, [0.0, 0.0], 0.0);
    // 700 km up, 10 degrees of the Earth's angle away: tan(elevation) = (cos 10 - R/r) / sin 10.
    let (r, away) = (RADIUS + 700.0, 10.0_f64.to_radians());
    let at = [r * away.cos(), r * away.sin(), 0.0];
    let elevation = ((away.cos() - RADIUS / r) / away.sin()).atan().to_degrees();
    let look = 80.0 - elevation;
    assert!((place.sin_elevation(at).asin().to_degrees() - elevation).abs() < 1e-9);
    assert!((place.cos_look(at).acos().to_degrees() - look).abs() < 1e-9);
    let sees = |mask, least, most| Sight::new(mask, least, most).unwrap().margin(&place, at) > 0.0;
    assert!(sees(elevation - 1e-6, 0.0, None) && !sees(elevation + 1e-6, 0.0, None));
    assert!(sees(0.0, 0.0, Some(look + 1e-6)) && !sees(0.0, 0.0, Some(look - 1e-6)));
}
