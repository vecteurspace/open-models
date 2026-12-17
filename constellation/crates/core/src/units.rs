//! Finite physical quantities. Constructors reject NaN and infinities so that every value
//! that enters a calculation is finite and carries its unit in its type.

macro_rules! quantity {
    ($name:ident, $unit:literal) => {
        #[doc = concat!("A finite quantity in ", $unit, ".")]
        #[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
        pub struct $name(f64);

        impl $name {
            #[doc = concat!("Builds a value in ", $unit, "; `None` when not finite.")]
            pub fn new(value: f64) -> Option<Self> {
                value.is_finite().then_some(Self(value))
            }

            #[doc = concat!("The value in ", $unit, ".")]
            pub fn get(self) -> f64 {
                self.0
            }
        }
    };
}

quantity!(Seconds, "seconds");
quantity!(Kilometres, "kilometres");
quantity!(Radians, "radians");

impl Radians {
    /// Converts finite degrees to radians.
    pub fn from_degrees(degrees: f64) -> Option<Self> {
        Self::new(degrees.to_radians())
    }

    /// The value in degrees.
    pub fn degrees(self) -> f64 {
        self.0.to_degrees()
    }
}
