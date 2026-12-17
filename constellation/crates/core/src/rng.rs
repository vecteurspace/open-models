//! Counter-based pseudo-random draws. A draw depends only on its key, never on the order in
//! which the simulation asks, so a run is reproducible from its inputs and seed.

/// Draw streams; each link event uses its own stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    /// Vessel to satellite message reception.
    Uplink = 1,
    /// Satellite to vessel acknowledgement.
    UplinkAck = 2,
    /// Satellite to gateway message reception.
    Downlink = 3,
    /// Gateway to satellite acknowledgement.
    DownlinkAck = 4,
}

fn splitmix64(state: u64) -> u64 {
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Uniform draw in [0, 1) for a key.
pub fn uniform(seed: u64, stream: Stream, a: u64, b: u64) -> f64 {
    let mut h = splitmix64(seed);
    for word in [stream as u64, a, b] {
        h = splitmix64(h ^ word);
    }
    (h >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// True when an event with probability `p` happens for this key.
pub fn happens(p: f64, seed: u64, stream: Stream, a: u64, b: u64) -> bool {
    p > 0.0 && uniform(seed, stream, a, b) < p
}
