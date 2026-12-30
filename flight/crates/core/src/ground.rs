//! The shape of the Earth, a place on it, what sees it, and the shadow behind it.

use crate::input::Answer;
use crate::sky::{cross, dot, norm, plus, unit, FLATTENING, RADIUS, V3};
use serde_json::Value;

/// The shape used for places and for the shadow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Earth {
    /// The WGS 84 ellipsoid.
    Wgs84,
    /// A sphere of the equatorial radius.
    Sphere,
}

impl Earth {
    /// The names a caller uses.
    pub const NAMES: [(&'static str, Self); 2] = [("wgs84", Self::Wgs84), ("sphere", Self::Sphere)];

    fn flattening(self) -> f64 {
        match self {
            Self::Wgs84 => FLATTENING,
            Self::Sphere => 0.0,
        }
    }

    /// Latitude, longitude (rad) and height (km) of a point in Earth-fixed axes.
    pub fn geodetic(self, r: V3) -> V3 {
        let f = self.flattening();
        let (e2, flat) = (f * (2.0 - f), r[0].hypot(r[1]));
        let mut lat = r[2].atan2(flat * (1.0 - e2));
        for _ in 0..4 {
            let s = lat.sin();
            lat = (r[2] + e2 * RADIUS / (1.0 - e2 * s * s).sqrt() * s).atan2(flat);
        }
        let (s, c) = lat.sin_cos();
        let n = RADIUS / (1.0 - e2 * s * s).sqrt();
        // This form holds at the poles too.
        [lat, r[1].atan2(r[0]), flat * c + r[2] * s - n * (1.0 - e2 * s * s)]
    }

    /// How far a satellite is from the edge of the shadow, km: positive in the light. The satellite
    /// and the direction to the Sun in any axes with the pole along z.
    #[inline]
    pub fn light(self, r: V3, sun: V3) -> f64 {
        // Stretched along the pole, the ellipsoid is a sphere and straight lines stay straight.
        let k = 1.0 / (1.0 - self.flattening());
        let r = [r[0], r[1], r[2] * k];
        let sun = unit([sun[0], sun[1], sun[2] * k]);
        let along = dot(r, sun).min(0.0);
        norm(plus(r, -along, sun)) - RADIUS
    }
}

/// A place on the ground, in Earth-fixed axes.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// Its position, km.
    pub at: V3,
    /// Straight up.
    pub up: V3,
}

impl Place {
    /// From a latitude, a longitude (degrees) and a height above the Earth (km).
    pub fn new(earth: Earth, [lat, lon]: [f64; 2], height: f64) -> Self {
        let ((s, c), (sl, cl)) = (lat.to_radians().sin_cos(), lon.to_radians().sin_cos());
        let f = earth.flattening();
        let e2 = f * (2.0 - f);
        let n = RADIUS / (1.0 - e2 * s * s).sqrt();
        Self { at: [(n + height) * c * cl, (n + height) * c * sl, (n * (1.0 - e2) + height) * s], up: [c * cl, c * sl, s] }
    }

    /// Sine of the elevation at which it sees a point.
    pub fn sin_elevation(&self, r: V3) -> f64 {
        dot(unit(plus(r, -1.0, self.at)), self.up)
    }

    /// Cosine of the angle, at a satellite, between the centre of the Earth and this place.
    pub fn cos_look(&self, r: V3) -> f64 {
        dot(unit(plus(r, -1.0, self.at)), unit(r))
    }
}

/// The side on which a place stands when it is straight abeam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Either.
    Both,
    /// Of somebody who flies along, head up.
    Left,
    /// Of somebody who flies along, head up.
    Right,
}

/// An instrument that takes a place only while it stands straight to the side, as a radar does that makes its picture from
/// the way it flies. A pass gives it one moment, the closest approach, or none.
#[derive(Clone, Copy, Debug)]
pub struct Abeam {
    /// Where it looks.
    pub side: Side,
    /// How long an image takes, s: that long the place is seen.
    pub seconds: f64,
}

/// When a satellite sees a place.
#[derive(Clone, Copy, Debug)]
pub struct Sight {
    sin_mask: f64,
    /// Cosine of the widest look angle.
    wide: Option<f64>,
    /// Cosine of the narrowest look angle.
    narrow: Option<f64>,
    /// Only straight to the side.
    pub abeam: Option<Abeam>,
}

impl Sight {
    /// Above `mask` degrees and, when given, with a look angle between `least` and `most` degrees.
    pub fn new(mask: f64, least: f64, most: Option<f64>) -> Answer<Self> {
        if most.is_some_and(|m| m <= least) {
            return Err(format!("max_look_deg must be greater than min_look_deg, {least}."));
        }
        let cosine = |angle: f64| angle.to_radians().cos();
        Ok(Self { sin_mask: mask.to_radians().sin(), wide: most.map(cosine), narrow: (least > 0.0).then(|| cosine(least)), abeam: None })
    }

    /// The names a caller uses for the sides, and the first for an instrument that sees during the whole pass.
    pub const SIDES: [(&'static str, Option<Side>); 4] =
        [("any", None), ("both", Some(Side::Both)), ("left", Some(Side::Left)), ("right", Some(Side::Right))];

    /// The same, but only straight to the side, for an image of so many seconds.
    pub fn abeam(self, side: Option<Side>, seconds: f64) -> Self {
        Self { abeam: side.map(|side| Abeam { side, seconds }), ..self }
    }

    /// The part around the vertical that the narrowest look angle leaves out: a ring has two edges on each side, and each of
    /// the two circles is easy to find by itself.
    pub fn hole(&self) -> Option<Self> {
        self.narrow.map(|narrow| Self { sin_mask: self.sin_mask, wide: Some(narrow), narrow: None, abeam: None })
    }

    /// Positive when the satellite at `r` sees the place, its [`Sight::hole`] included. In km, with one top for each pass.
    #[inline]
    pub fn margin(&self, place: &Place, r: V3) -> f64 {
        let ray = plus(r, -1.0, place.at);
        let range = norm(ray);
        let rise = dot(ray, place.up) - self.sin_mask * range;
        self.wide.map_or(rise, |wide| rise.min(dot(ray, unit(r)) - wide * range))
    }

    /// The widest angle at the centre of the Earth between a place and a satellite at this radius that sees it, rad. Half a degree
    /// too wide, for up at a place does not point away from the centre.
    pub fn widest(&self, place: &Place, radius: f64) -> f64 {
        let (low, share) = (self.sin_mask.asin(), norm(place.at) / radius);
        let above = (share * low.cos()).clamp(-1.0, 1.0).acos() - low;
        let inside = self.wide.map(f64::acos).filter(|look| look.sin() < share).map_or(above, |look| (look.sin() / share).asin() - look);
        above.min(inside) + 0.5_f64.to_radians()
    }

    /// Whether a place that is straight abeam of a satellite at `r`, on its way along `v` over the ground, is one it takes.
    pub fn takes(&self, side: Side, place: &Place, r: V3, v: V3) -> bool {
        let right = dot(plus(place.at, -1.0, r), cross(v, r)) > 0.0;
        self.narrow.is_none_or(|narrow| place.cos_look(r) <= narrow) && (side == Side::Both || right == (side == Side::Right))
    }
}

/// `[[lat, lon], ...]` as places at the height of the ellipsoid.
pub fn places(earth: Earth, rows: &[Value], name: &str) -> Answer<(Vec<[f64; 2]>, Vec<Place>)> {
    let at = rows.iter().enumerate().map(|(i, v)| crate::input::place(v, &format!("{name}[{i}]"))).collect::<Answer<Vec<_>>>()?;
    let places = at.iter().map(|&p| Place::new(earth, p, 0.0)).collect();
    Ok((at, places))
}

#[cfg(test)]
#[path = "../../../tests/ground.rs"]
mod tests;
