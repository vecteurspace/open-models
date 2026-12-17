//! Exact rational arithmetic for screening and audit decisions. Inputs are read as the
//! shortest round-trip decimal of their binary64 value; results never round.

use std::cmp::Ordering;

/// A reduced fraction with positive denominator. Operations are checked and return `None`
/// instead of overflowing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    num: i128,
    den: i128,
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Ratio {
    /// `num / den`, reduced; `None` for a zero denominator.
    pub fn new(num: i128, den: i128) -> Option<Self> {
        if den == 0 {
            return None;
        }
        let g = gcd(num, den).max(1);
        let sign = if den < 0 { -1 } else { 1 };
        Some(Self { num: sign * (num / g), den: sign * (den / g) })
    }

    /// An integer.
    pub fn integer(value: i128) -> Self {
        Self { num: value, den: 1 }
    }

    /// Exact value of the shortest decimal that round-trips `value`.
    pub fn from_f64(value: f64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        Self::parse_decimal(&format!("{value}"))
    }

    /// Parses `-12.50`, `3`, `1e-7` style decimals exactly (at most 30 digits).
    pub fn parse_decimal(text: &str) -> Option<Self> {
        let (negative, body) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (mantissa, exponent) = match body.find(['e', 'E']) {
            Some(i) => (&body[..i], body[i + 1..].parse::<i32>().ok()?),
            None => (body, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits: String = [whole, fraction].concat();
        if digits.is_empty() || digits.len() > 30 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut num: i128 = digits.parse().ok()?;
        let shift = exponent.checked_sub(i32::try_from(fraction.len()).ok()?)?;
        if !(-30..=30).contains(&shift) {
            return None;
        }
        let power = 10i128.checked_pow(shift.unsigned_abs())?;
        if negative {
            num = -num;
        }
        if shift >= 0 {
            Self::new(num.checked_mul(power)?, 1)
        } else {
            Self::new(num, power)
        }
    }

    /// Numerator after reduction.
    pub fn numerator(self) -> i128 {
        self.num
    }

    /// Denominator after reduction (positive).
    pub fn denominator(self) -> i128 {
        self.den
    }

    /// `self + other`.
    pub fn checked_add(self, other: Self) -> Option<Self> {
        let num = self.num.checked_mul(other.den)?.checked_add(other.num.checked_mul(self.den)?)?;
        Self::new(num, self.den.checked_mul(other.den)?)
    }

    /// `self - other`.
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        self.checked_add(Self { num: other.num.checked_neg()?, den: other.den })
    }

    /// `self * other`.
    pub fn checked_mul(self, other: Self) -> Option<Self> {
        Self::new(self.num.checked_mul(other.num)?, self.den.checked_mul(other.den)?)
    }

    /// `self / other`; `None` when dividing by zero.
    pub fn checked_div(self, other: Self) -> Option<Self> {
        Self::new(self.num.checked_mul(other.den)?, self.den.checked_mul(other.num)?)
    }

    /// Exact ordering (checked cross-multiplication).
    pub fn compare(self, other: Self) -> Option<Ordering> {
        Some(self.num.checked_mul(other.den)?.cmp(&other.num.checked_mul(self.den)?))
    }

    /// Nearest binary64 value, for display and plots only.
    pub fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// `self * scale` when that is an integer.
    pub fn scaled_integer(self, scale: i128) -> Option<i128> {
        let scaled = self.num.checked_mul(scale)?;
        (scaled % self.den == 0).then_some(scaled / self.den)
    }

    /// Exact decimal text (`-0.0001`, `+` never added) or `num/den` when not terminating.
    pub fn exact_text(self) -> String {
        let (mut twos, mut fives, mut rest) = (0u32, 0u32, self.den);
        while rest % 2 == 0 {
            rest /= 2;
            twos += 1;
        }
        while rest % 5 == 0 {
            rest /= 5;
            fives += 1;
        }
        let places = twos.max(fives);
        let scaled = 10i128.checked_pow(places).and_then(|p| self.scaled_integer(p));
        match (rest, scaled) {
            (1, Some(value)) => decimal_text(value, places),
            _ => format!("{}/{}", self.num, self.den),
        }
    }
}

/// Text of `value / 10^places` with trailing zeros removed.
fn decimal_text(value: i128, places: u32) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let digits = value.unsigned_abs().to_string();
    if places == 0 {
        return format!("{sign}{digits}");
    }
    let width = places as usize + 1;
    let padded = format!("{digits:0>width$}");
    let (whole, fraction) = padded.split_at(padded.len() - places as usize);
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}
