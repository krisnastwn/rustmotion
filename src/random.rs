//! Deterministic randomness: `random(seed)` and 2D/3D gradient noise (like `@remotion/noise`).
//!
//! The result is always the same for the same seed — on every frame, thread, machine, and Rust version
//! (it avoids `DefaultHasher`, whose stability isn't guaranteed).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// Values that can be used as a seed.
pub trait Seed {
    fn seed_hash(&self) -> u64;
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

impl Seed for str {
    fn seed_hash(&self) -> u64 {
        fnv(self.as_bytes(), FNV_OFFSET)
    }
}
impl Seed for String {
    fn seed_hash(&self) -> u64 {
        self.as_str().seed_hash()
    }
}
impl<T: Seed + ?Sized> Seed for &T {
    fn seed_hash(&self) -> u64 {
        (**self).seed_hash()
    }
}
macro_rules! int_seed {
    ($($t:ty),*) => {$(
        impl Seed for $t {
            fn seed_hash(&self) -> u64 { fnv(&(*self as i64).to_le_bytes(), FNV_OFFSET ^ 0x9e37) }
        }
    )*};
}
int_seed!(i8, i16, i32, i64, u8, u16, u32, u64, usize, isize);
impl Seed for f32 {
    fn seed_hash(&self) -> u64 {
        fnv(&self.to_bits().to_le_bytes(), FNV_OFFSET ^ 0xf32)
    }
}
impl Seed for f64 {
    fn seed_hash(&self) -> u64 {
        fnv(&self.to_bits().to_le_bytes(), FNV_OFFSET ^ 0xf64)
    }
}
impl<A: Seed, B: Seed> Seed for (A, B) {
    fn seed_hash(&self) -> u64 {
        mix(self.0.seed_hash() ^ mix(self.1.seed_hash()).rotate_left(17))
    }
}
impl<A: Seed, B: Seed, C: Seed> Seed for (A, B, C) {
    fn seed_hash(&self) -> u64 {
        (( &self.0, &self.1), &self.2).seed_hash()
    }
}

/// SplitMix64 finalizer.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Deterministic random number in `[0, 1)` (like `random(seed)` in Remotion).
///
/// ```
/// use rustmotion::random;
/// assert_eq!(random("star-3"), random("star-3"));
/// assert_ne!(random(1), random(2));
/// let r = random(("particle", 7));
/// assert!((0.0..1.0).contains(&r));
/// ```
pub fn random(seed: impl Seed) -> f32 {
    (mix(seed.seed_hash()) >> 40) as f32 / (1u64 << 24) as f32
}

/// Random in the range `[min, max)`.
pub fn random_range(seed: impl Seed, min: f32, max: f32) -> f32 {
    min + (max - min) * random(seed)
}

// ----------------------------------------------------------------------------
// Gradient (Perlin) noise
// ----------------------------------------------------------------------------

type Perm = Arc<[u8; 512]>;

fn perm(seed: u64) -> Perm {
    thread_local! {
        static CACHE: RefCell<HashMap<u64, Perm>> = RefCell::new(HashMap::new());
    }
    CACHE.with(|c| {
        c.borrow_mut()
            .entry(seed)
            .or_insert_with(|| {
                let mut p: [u8; 256] = std::array::from_fn(|i| i as u8);
                let mut s = seed;
                for i in (1..256).rev() {
                    s = mix(s);
                    p.swap(i, (s % (i as u64 + 1)) as usize);
                }
                let mut out = [0u8; 512];
                for i in 0..512 {
                    out[i] = p[i & 255];
                }
                Arc::new(out)
            })
            .clone()
    })
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn grad2(h: u8, x: f32, y: f32) -> f32 {
    const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const G: [(f32, f32); 8] = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (D, D), (-D, D), (D, -D), (-D, -D)];
    let (gx, gy) = G[(h & 7) as usize];
    gx * x + gy * y
}

fn grad3(h: u8, x: f32, y: f32, z: f32) -> f32 {
    match h & 15 {
        0 => x + y,
        1 => -x + y,
        2 => x - y,
        3 => -x - y,
        4 => x + z,
        5 => -x + z,
        6 => x - z,
        7 => -x - z,
        8 => y + z,
        9 => -y + z,
        10 => y - z,
        11 => -y - z,
        12 => x + y,
        13 => -x + y,
        14 => -y + z,
        _ => -y - z,
    }
}

/// Smooth 2D noise in `[-1, 1]`. Same as `noise2D(seed, x, y)` in Remotion.
pub fn noise2d(seed: impl Seed, x: f32, y: f32) -> f32 {
    let p = perm(seed.seed_hash());
    let (xi, yi) = (x.floor(), y.floor());
    let (xf, yf) = (x - xi, y - yi);
    let (xi, yi) = ((xi as i64 & 255) as usize, (yi as i64 & 255) as usize);
    let (u, v) = (fade(xf), fade(yf));
    let aa = p[p[xi] as usize + yi];
    let ab = p[p[xi] as usize + yi + 1];
    let ba = p[p[xi + 1] as usize + yi];
    let bb = p[p[xi + 1] as usize + yi + 1];
    let x1 = lerp(grad2(aa, xf, yf), grad2(ba, xf - 1.0, yf), u);
    let x2 = lerp(grad2(ab, xf, yf - 1.0), grad2(bb, xf - 1.0, yf - 1.0), u);
    (lerp(x1, x2, v) * 1.414).clamp(-1.0, 1.0)
}

/// Smooth 3D noise in `[-1, 1]` (use `z` as time for flowing animation).
pub fn noise3d(seed: impl Seed, x: f32, y: f32, z: f32) -> f32 {
    let p = perm(seed.seed_hash());
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (xf, yf, zf) = (x - xi, y - yi, z - zi);
    let (xi, yi, zi) = ((xi as i64 & 255) as usize, (yi as i64 & 255) as usize, (zi as i64 & 255) as usize);
    let (u, v, w) = (fade(xf), fade(yf), fade(zf));
    let a = p[xi] as usize + yi;
    let aa = p[a] as usize + zi;
    let ab = p[a + 1] as usize + zi;
    let b = p[xi + 1] as usize + yi;
    let ba = p[b] as usize + zi;
    let bb = p[b + 1] as usize + zi;
    let r = lerp(
        lerp(
            lerp(grad3(p[aa], xf, yf, zf), grad3(p[ba], xf - 1.0, yf, zf), u),
            lerp(grad3(p[ab], xf, yf - 1.0, zf), grad3(p[bb], xf - 1.0, yf - 1.0, zf), u),
            v,
        ),
        lerp(
            lerp(grad3(p[aa + 1], xf, yf, zf - 1.0), grad3(p[ba + 1], xf - 1.0, yf, zf - 1.0), u),
            lerp(grad3(p[ab + 1], xf, yf - 1.0, zf - 1.0), grad3(p[bb + 1], xf - 1.0, yf - 1.0, zf - 1.0), u),
            v,
        ),
        w,
    );
    r.clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_is_deterministic_and_uniformish() {
        assert_eq!(random("a"), random("a"));
        assert_eq!(random(42), random(42i64));
        let n = 10_000;
        let mean: f32 = (0..n).map(random).sum::<f32>() / n as f32;
        assert!((mean - 0.5).abs() < 0.02, "mean {mean}");
        assert!((0..n).all(|i| (0.0..1.0).contains(&random(("x", i)))));
    }

    #[test]
    fn noise_is_smooth_and_bounded() {
        let mut prev = noise2d("s", 0.0, 0.3);
        let mut max_step = 0.0f32;
        for i in 1..1000 {
            let v = noise2d("s", i as f32 * 0.01, 0.3);
            assert!((-1.0..=1.0).contains(&v));
            max_step = max_step.max((v - prev).abs());
            prev = v;
        }
        assert!(max_step < 0.05, "noise is not smooth: {max_step}");
        assert_eq!(noise3d(1, 0.5, 1.5, 2.5), noise3d(1, 0.5, 1.5, 2.5));
        assert_ne!(noise2d(1, 0.5, 0.5), noise2d(2, 0.5, 0.5));
        // There is real variation.
        let vals: Vec<f32> = (0..200).map(|i| noise3d("v", i as f32 * 0.37, 0.0, 1.1)).collect();
        assert!(vals.iter().cloned().fold(0.0, f32::max) > 0.3);
    }
}
