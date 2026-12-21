//! Animation helpers: `interpolate`, `spring`, and `Easing` (similar to the Remotion API).

/// Behaviour outside the input range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Extrapolate {
    /// Continue the line linearly (Remotion's default).
    #[default]
    Extend,
    /// Clamp to the nearest output value.
    Clamp,
    /// Return the input value unchanged.
    Identity,
}

/// Easing curve. All variants accept `t` in 0..=1.
#[derive(Clone, Copy, Debug, Default)]
pub enum Easing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    /// `cubic-bezier(x1, y1, x2, y2)` as in CSS.
    Bezier(f32, f32, f32, f32),
    /// Overshoots the target slightly, then settles back.
    BackOut,
    Bounce,
    ElasticOut,
}

impl Easing {
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Easing::Linear => t,
            Easing::EaseIn => Easing::Bezier(0.42, 0.0, 1.0, 1.0).apply(t),
            Easing::EaseOut => Easing::Bezier(0.0, 0.0, 0.58, 1.0).apply(t),
            Easing::EaseInOut => Easing::Bezier(0.42, 0.0, 0.58, 1.0).apply(t),
            Easing::Bezier(x1, y1, x2, y2) => cubic_bezier(x1, y1, x2, y2, t),
            Easing::BackOut => {
                let c1 = 1.70158;
                let c3 = c1 + 1.0;
                1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
            }
            Easing::Bounce => bounce_out(t),
            Easing::ElasticOut => {
                if t <= 0.0 || t >= 1.0 {
                    return t.clamp(0.0, 1.0);
                }
                let c4 = (2.0 * std::f32::consts::PI) / 3.0;
                2f32.powf(-10.0 * t) * ((t * 10.0 - 0.75) * c4).sin() + 1.0
            }
        }
    }
}

fn bounce_out(t: f32) -> f32 {
    let (n1, d1) = (7.5625, 2.75);
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        let t = t - 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        let t = t - 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / d1;
        n1 * t * t + 0.984375
    }
}

fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if x <= 0.0 || x >= 1.0 {
        return x;
    }
    let bez = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let dbez = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * a + 6.0 * u * t * (b - a) + 3.0 * t * t * (1.0 - b)
    };
    // Newton-Raphson, falling back to bisection.
    let mut t = x;
    for _ in 0..8 {
        let err = bez(x1, x2, t) - x;
        if err.abs() < 1e-6 {
            return bez(y1, y2, t);
        }
        let d = dbez(x1, x2, t);
        if d.abs() < 1e-6 {
            break;
        }
        t -= err / d;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    t = x;
    for _ in 0..40 {
        let v = bez(x1, x2, t);
        if (v - x).abs() < 1e-6 {
            break;
        }
        if v < x { lo = t } else { hi = t }
        t = (lo + hi) / 2.0;
    }
    bez(y1, y2, t)
}

/// Full options for [`interpolate_with`].
#[derive(Clone, Copy, Debug, Default)]
pub struct InterpolateOptions {
    pub easing: Easing,
    pub left: Extrapolate,
    pub right: Extrapolate,
}

impl InterpolateOptions {
    /// Clamp on both sides — the most common choice for animations.
    pub fn clamp() -> Self {
        Self { easing: Easing::Linear, left: Extrapolate::Clamp, right: Extrapolate::Clamp }
    }
    pub fn easing(mut self, e: Easing) -> Self {
        self.easing = e;
        self
    }
}

/// Map `input` from `input_range` to `output_range` (linear, extrapolate extend).
///
/// ```
/// use rustmotion::interpolate;
/// assert_eq!(interpolate(15.0, &[0.0, 30.0], &[0.0, 1.0]), 0.5);
/// ```
pub fn interpolate(input: f32, input_range: &[f32], output_range: &[f32]) -> f32 {
    interpolate_with(input, input_range, output_range, InterpolateOptions::default())
}

/// Like [`interpolate`], but the result is clamped to output_range.
pub fn interpolate_clamped(input: f32, input_range: &[f32], output_range: &[f32]) -> f32 {
    interpolate_with(input, input_range, output_range, InterpolateOptions::clamp())
}

pub fn interpolate_with(
    input: f32,
    input_range: &[f32],
    output_range: &[f32],
    opts: InterpolateOptions,
) -> f32 {
    assert!(input_range.len() >= 2, "input_range needs at least 2 values");
    assert_eq!(input_range.len(), output_range.len(), "input_range and output_range must have the same length");
    assert!(
        input_range.windows(2).all(|w| w[0] < w[1]),
        "input_range must be strictly increasing"
    );
    // Pick the segment.
    let n = input_range.len();
    let mut i = 0;
    while i < n - 2 && input > input_range[i + 1] {
        i += 1;
    }
    let (in0, in1) = (input_range[i], input_range[i + 1]);
    let (out0, out1) = (output_range[i], output_range[i + 1]);

    let mut x = input;
    if x < in0 {
        match opts.left {
            Extrapolate::Clamp => x = in0,
            Extrapolate::Identity => return input,
            Extrapolate::Extend => {}
        }
    }
    if x > in1 {
        match opts.right {
            Extrapolate::Clamp => x = in1,
            Extrapolate::Identity => return input,
            Extrapolate::Extend => {}
        }
    }
    let mut t = (x - in0) / (in1 - in0);
    if (0.0..=1.0).contains(&t) {
        t = opts.easing.apply(t);
    }
    out0 + (out1 - out0) * t
}

/// Spring physics configuration (defaults match Remotion).
#[derive(Clone, Copy, Debug)]
pub struct SpringConfig {
    pub damping: f32,
    pub mass: f32,
    pub stiffness: f32,
    pub overshoot_clamping: bool,
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self { damping: 10.0, mass: 1.0, stiffness: 100.0, overshoot_clamping: false }
    }
}

impl SpringConfig {
    /// Smooth spring without bouncing.
    pub fn smooth() -> Self {
        Self { damping: 200.0, ..Default::default() }
    }
    /// Bouncy spring.
    pub fn bouncy() -> Self {
        Self { damping: 8.0, stiffness: 180.0, ..Default::default() }
    }
}

/// Spring animation from 0 to 1 (computed analytically, deterministic per frame).
pub fn spring(frame: f32, fps: f32, config: SpringConfig) -> f32 {
    spring_from_to(frame, fps, config, 0.0, 1.0)
}

pub fn spring_from_to(frame: f32, fps: f32, c: SpringConfig, from: f32, to: f32) -> f32 {
    if frame <= 0.0 {
        return from;
    }
    let t = frame / fps;
    let w0 = (c.stiffness / c.mass).sqrt();
    let zeta = c.damping / (2.0 * (c.stiffness * c.mass).sqrt());
    let x0 = -1.0f32; // initial displacement relative to the target
    let v0 = 0.0f32;
    let x = if zeta < 1.0 {
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        (-zeta * w0 * t).exp() * (x0 * (wd * t).cos() + (v0 + zeta * w0 * x0) / wd * (wd * t).sin())
    } else if (zeta - 1.0).abs() < 1e-6 {
        (-w0 * t).exp() * (x0 + (v0 + w0 * x0) * t)
    } else {
        let s = (zeta * zeta - 1.0).sqrt();
        let r1 = -w0 * (zeta - s);
        let r2 = -w0 * (zeta + s);
        let c2 = (v0 - r1 * x0) / (r2 - r1);
        let c1 = x0 - c2;
        c1 * (r1 * t).exp() + c2 * (r2 * t).exp()
    };
    let mut p = 1.0 + x;
    if c.overshoot_clamping {
        p = p.min(1.0);
    }
    from + (to - from) * p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolate_basic() {
        assert_eq!(interpolate(15.0, &[0.0, 30.0], &[0.0, 1.0]), 0.5);
        assert_eq!(interpolate(60.0, &[0.0, 30.0], &[0.0, 1.0]), 2.0);
        assert_eq!(interpolate_clamped(60.0, &[0.0, 30.0], &[0.0, 1.0]), 1.0);
        assert_eq!(interpolate_clamped(-5.0, &[0.0, 30.0], &[0.0, 1.0]), 0.0);
    }

    #[test]
    fn interpolate_multi_segment() {
        let r = [0.0, 10.0, 20.0];
        let o = [0.0, 1.0, 0.0];
        assert_eq!(interpolate(5.0, &r, &o), 0.5);
        assert_eq!(interpolate(10.0, &r, &o), 1.0);
        assert_eq!(interpolate(15.0, &r, &o), 0.5);
    }

    #[test]
    fn easing_endpoints() {
        for e in [Easing::Linear, Easing::EaseIn, Easing::EaseOut, Easing::EaseInOut, Easing::BackOut, Easing::Bounce, Easing::ElasticOut] {
            assert!((e.apply(0.0)).abs() < 1e-4, "{e:?}");
            assert!((e.apply(1.0) - 1.0).abs() < 1e-4, "{e:?}");
        }
        assert!((Easing::EaseInOut.apply(0.5) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn spring_settles() {
        assert_eq!(spring(0.0, 30.0, SpringConfig::default()), 0.0);
        let end = spring(120.0, 30.0, SpringConfig::default());
        assert!((end - 1.0).abs() < 1e-3);
        let smooth_max = (0..120).map(|f| spring(f as f32, 30.0, SpringConfig::smooth())).fold(0.0, f32::max);
        assert!(smooth_max <= 1.0 + 1e-4);
        let bouncy_max = (0..120).map(|f| spring(f as f32, 30.0, SpringConfig::default())).fold(0.0, f32::max);
        assert!(bouncy_max > 1.0);
    }
}
