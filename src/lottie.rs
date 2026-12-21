//! Lottie animations (like `@remotion/lottie`): a pure-Rust player for the common subset of
//! the Bodymovin JSON format.
//!
//! Supported: shape layers (groups, rectangles, ellipses, paths, fills, strokes, trim paths,
//! group transforms), solid layers, null layers & parenting, precompositions, animated
//! properties with bezier easing and hold keyframes, layer in/out points and start offsets.
//! Not supported (ignored): text layers, image layers, masks, mattes, gradients (drawn with
//! their first colour), expressions, effects, 3D.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use serde_json::Value;
use tiny_skia::{PathBuilder, Transform};

use crate::images::LoopBehavior;
use crate::node::{group, Color, Node, Shape};
use crate::Ctx;

// ----------------------------------------------------------------------------
// Animated properties
// ----------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Keyframe {
    t: f32,
    s: Vec<f32>,
    e: Option<Vec<f32>>,
    /// Easing handles: out of this keyframe, into the next.
    o: (f32, f32),
    i: (f32, f32),
    hold: bool,
}

#[derive(Clone, Debug)]
enum Prop {
    Static(Vec<f32>),
    Animated(Vec<Keyframe>),
}

impl Default for Prop {
    fn default() -> Self {
        Prop::Static(Vec::new())
    }
}

fn num(v: &Value) -> Option<f32> {
    v.as_f64().map(|f| f as f32)
}

/// A number, or the first element of an array (easing handles can be either).
fn first(v: Option<&Value>, default: f32) -> f32 {
    match v {
        Some(Value::Array(a)) => a.first().and_then(num).unwrap_or(default),
        Some(v) => num(v).unwrap_or(default),
        None => default,
    }
}

/// Values as a flat `Vec<f32>`: a number, an array of numbers, or bezier shape data.
fn values(v: &Value) -> Option<Vec<f32>> {
    match v {
        Value::Number(_) => Some(vec![num(v)?]),
        Value::Array(a) if a.first().is_some_and(Value::is_object) => bezier_values(&a[0]),
        Value::Array(a) => Some(a.iter().filter_map(num).collect()),
        Value::Object(_) => bezier_values(v),
        _ => None,
    }
}

/// Bezier shape `{v, i, o, c}` → `[closed, vx, vy, ix, iy, ox, oy, ...]`.
fn bezier_values(v: &Value) -> Option<Vec<f32>> {
    let pts = |k: &str| -> Vec<(f32, f32)> {
        v.get(k).and_then(Value::as_array).map(|a| a.iter().map(|p| (first(p.get(0), 0.0), first(p.get(1), 0.0))).collect()).unwrap_or_default()
    };
    let (vs, is, os) = (pts("v"), pts("i"), pts("o"));
    let mut out = vec![if v.get("c").and_then(Value::as_bool).unwrap_or(false) { 1.0 } else { 0.0 }];
    for (k, p) in vs.iter().enumerate() {
        let i = is.get(k).copied().unwrap_or_default();
        let o = os.get(k).copied().unwrap_or_default();
        out.extend([p.0, p.1, i.0, i.1, o.0, o.1]);
    }
    Some(out)
}

impl Prop {
    fn parse(v: Option<&Value>) -> Prop {
        let Some(v) = v else { return Prop::default() };
        let k = v.get("k").unwrap_or(v);
        let animated = v.get("a").and_then(Value::as_i64) == Some(1) || k.as_array().is_some_and(|a| a.first().is_some_and(|f| f.get("t").is_some()));
        if animated {
            if let Some(arr) = k.as_array() {
                let kfs: Vec<Keyframe> = arr
                    .iter()
                    .filter_map(|kf| {
                        Some(Keyframe {
                            t: num(kf.get("t")?)?,
                            s: kf.get("s").and_then(values).unwrap_or_default(),
                            e: kf.get("e").and_then(values),
                            o: (first(kf.get("o").and_then(|o| o.get("x")), 0.0), first(kf.get("o").and_then(|o| o.get("y")), 0.0)),
                            i: (first(kf.get("i").and_then(|o| o.get("x")), 1.0), first(kf.get("i").and_then(|o| o.get("y")), 1.0)),
                            hold: kf.get("h").and_then(Value::as_i64) == Some(1),
                        })
                    })
                    .collect();
                if !kfs.is_empty() {
                    return Prop::Animated(kfs);
                }
            }
        }
        Prop::Static(values(k).unwrap_or_default())
    }

    fn at(&self, t: f32) -> Vec<f32> {
        let kfs = match self {
            Prop::Static(v) => return v.clone(),
            Prop::Animated(k) => k,
        };
        if t <= kfs[0].t || kfs.len() == 1 {
            return kfs[0].s.clone();
        }
        for w in kfs.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if t < b.t {
                if a.hold {
                    return a.s.clone();
                }
                let to = a.e.as_ref().unwrap_or(&b.s);
                let p = ((t - a.t) / (b.t - a.t).max(1e-6)).clamp(0.0, 1.0);
                let k = cubic_bezier(a.o.0, a.o.1, a.i.0, a.i.1, p);
                return a.s.iter().zip(to).map(|(x, y)| x + (y - x) * k).collect();
            }
        }
        let last = &kfs[kfs.len() - 1];
        // Old format: the last keyframe may only carry `t`; use the previous one's end value.
        if last.s.is_empty() {
            let prev = &kfs[kfs.len() - 2];
            return prev.e.clone().unwrap_or_else(|| prev.s.clone());
        }
        last.s.clone()
    }

    fn get(&self, t: f32, i: usize, default: f32) -> f32 {
        self.at(t).get(i).copied().unwrap_or(default)
    }
}

/// CSS-style `cubic-bezier(x1, y1, x2, y2)` evaluated at `x`.
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if (x1 - y1).abs() < 1e-6 && (x2 - y2).abs() < 1e-6 {
        return x;
    }
    let bez = |a: f32, b: f32, t: f32| 3.0 * a * t * (1.0 - t).powi(2) + 3.0 * b * t * t * (1.0 - t) + t * t * t;
    // Bisection on x(t) — robust for every valid handle.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if bez(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(y1, y2, (lo + hi) / 2.0)
}

// ----------------------------------------------------------------------------
// Model
// ----------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct Xform {
    anchor: Prop,
    position: Prop,
    /// Split position (`p.s = true`): separate x and y.
    px: Option<(Prop, Prop)>,
    scale: Prop,
    rotation: Prop,
    opacity: Prop,
}

impl Xform {
    fn parse(v: Option<&Value>) -> Xform {
        let Some(v) = v else { return Xform::default() };
        let p = v.get("p");
        let px = p.filter(|p| p.get("s").and_then(Value::as_bool) == Some(true)).map(|p| (Prop::parse(p.get("x")), Prop::parse(p.get("y"))));
        Xform {
            anchor: Prop::parse(v.get("a")),
            position: Prop::parse(p),
            px,
            scale: Prop::parse(v.get("s")),
            rotation: Prop::parse(v.get("r").or_else(|| v.get("rz"))),
            opacity: Prop::parse(v.get("o")),
        }
    }

    fn matrix(&self, t: f32) -> Transform {
        let (px, py) = match &self.px {
            Some((x, y)) => (x.get(t, 0, 0.0), y.get(t, 0, 0.0)),
            None => (self.position.get(t, 0, 0.0), self.position.get(t, 1, 0.0)),
        };
        Transform::from_translate(px, py)
            .pre_concat(Transform::from_rotate(self.rotation.get(t, 0, 0.0)))
            .pre_scale(self.scale.get(t, 0, 100.0) / 100.0, self.scale.get(t, 1, 100.0) / 100.0)
            .pre_translate(-self.anchor.get(t, 0, 0.0), -self.anchor.get(t, 1, 0.0))
    }

    fn opacity(&self, t: f32) -> f32 {
        (self.opacity.get(t, 0, 100.0) / 100.0).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
enum Item {
    Group(Vec<Item>),
    Rect { p: Prop, s: Prop, r: Prop },
    Ellipse { p: Prop, s: Prop },
    Path(Prop),
    Fill { c: Prop, o: Prop },
    Stroke { c: Prop, o: Prop, w: Prop },
    Trim { s: Prop, e: Prop, o: Prop },
    Transform(Xform),
    Other,
}

impl Item {
    fn parse(v: &Value) -> Item {
        if v.get("hd").and_then(Value::as_bool) == Some(true) {
            return Item::Other;
        }
        let p = |k: &str| Prop::parse(v.get(k));
        match v.get("ty").and_then(Value::as_str).unwrap_or("") {
            "gr" => Item::Group(v.get("it").and_then(Value::as_array).map(|a| a.iter().map(Item::parse).collect()).unwrap_or_default()),
            "rc" => Item::Rect { p: p("p"), s: p("s"), r: p("r") },
            "el" => Item::Ellipse { p: p("p"), s: p("s") },
            "sh" => Item::Path(p("ks")),
            "fl" => Item::Fill { c: p("c"), o: p("o") },
            "st" => Item::Stroke { c: p("c"), o: p("o"), w: p("w") },
            // Gradients: approximated by their first colour stop.
            "gf" | "gs" => {
                let stops = v.get("g").map(|g| Prop::parse(g.get("k"))).unwrap_or_default();
                let c = match stops {
                    Prop::Static(s) if s.len() >= 4 => Prop::Static(s[1..4].to_vec()),
                    _ => Prop::Static(vec![0.5, 0.5, 0.5]),
                };
                if v.get("ty").and_then(Value::as_str) == Some("gf") { Item::Fill { c, o: p("o") } } else { Item::Stroke { c, o: p("o"), w: p("w") } }
            }
            "tm" => Item::Trim { s: p("s"), e: p("e"), o: p("o") },
            "tr" => Item::Transform(Xform::parse(Some(v))),
            _ => Item::Other,
        }
    }

    fn is_style(&self) -> bool {
        matches!(self, Item::Fill { .. } | Item::Stroke { .. })
    }
}

#[derive(Clone, Debug)]
struct Layer {
    ind: Option<i64>,
    parent: Option<i64>,
    ty: i64,
    ip: f32,
    op: f32,
    st: f32,
    stretch: f32,
    ks: Xform,
    shapes: Vec<Item>,
    ref_id: Option<String>,
    solid: Option<(Color, f32, f32)>,
    size: (f32, f32),
}

impl Layer {
    fn parse(v: &Value) -> Option<Layer> {
        if v.get("hd").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let f = |k: &str, d: f32| v.get(k).and_then(num).unwrap_or(d);
        let solid = v.get("sc").and_then(Value::as_str).and_then(Color::parse).map(|c| (c, f("sw", 0.0), f("sh", 0.0)));
        Some(Layer {
            ind: v.get("ind").and_then(Value::as_i64),
            parent: v.get("parent").and_then(Value::as_i64),
            ty: v.get("ty").and_then(Value::as_i64).unwrap_or(-1),
            ip: f("ip", 0.0),
            op: f("op", f32::MAX),
            st: f("st", 0.0),
            stretch: f("sr", 1.0).max(1e-3),
            ks: Xform::parse(v.get("ks")),
            shapes: v.get("shapes").and_then(Value::as_array).map(|a| a.iter().map(Item::parse).collect()).unwrap_or_default(),
            ref_id: v.get("refId").and_then(Value::as_str).map(String::from),
            solid,
            size: (f("w", 0.0), f("h", 0.0)),
        })
    }
}

struct Anim {
    width: f32,
    height: f32,
    fps: f32,
    ip: f32,
    op: f32,
    layers: Vec<Layer>,
    assets: HashMap<String, Vec<Layer>>,
}

/// A Lottie animation, parsed once. Cheap to clone.
#[derive(Clone)]
pub struct Lottie {
    anim: Arc<Anim>,
}

fn parse_layers(v: Option<&Value>) -> Vec<Layer> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Layer::parse).collect()).unwrap_or_default()
}

impl Lottie {
    pub fn from_json(json: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(json).map_err(|e| format!("invalid Lottie JSON: {e}"))?;
        let f = |k: &str| v.get(k).and_then(num).ok_or_else(|| format!("Lottie JSON has no '{k}'"));
        let mut assets = HashMap::new();
        for a in v.get("assets").and_then(Value::as_array).into_iter().flatten() {
            if let (Some(id), Some(_)) = (a.get("id").and_then(Value::as_str), a.get("layers")) {
                assets.insert(id.to_string(), parse_layers(a.get("layers")));
            }
        }
        Ok(Self {
            anim: Arc::new(Anim { width: f("w")?, height: f("h")?, fps: f("fr")?, ip: f("ip").unwrap_or(0.0), op: f("op")?, layers: parse_layers(v.get("layers")), assets }),
        })
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let p = path.as_ref();
        let s = std::fs::read_to_string(p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
        Self::from_json(&s).map_err(|e| format!("{}: {e}", p.display()))
    }

    pub fn width(&self) -> f32 {
        self.anim.width
    }
    pub fn height(&self) -> f32 {
        self.anim.height
    }
    /// The animation's own frame rate.
    pub fn fps(&self) -> f32 {
        self.anim.fps
    }
    /// Length in seconds.
    pub fn duration(&self) -> f32 {
        (self.anim.op - self.anim.ip) / self.anim.fps
    }
    /// Length in frames at the composition's `fps` (like `getLottieMetadata()`).
    pub fn duration_in_frames(&self, fps: f32) -> i64 {
        (self.duration() * fps).round() as i64
    }

    /// The scene at animation frame `t` (in the animation's own coordinates and frame numbers).
    pub fn frame(&self, t: f32) -> Node {
        render_layers(&self.anim, &self.anim.layers, t)
    }
}

fn layer_matrix(layers: &[Layer], l: &Layer, t: f32, depth: usize) -> Transform {
    let own = l.ks.matrix(t);
    match l.parent.and_then(|p| layers.iter().find(|x| x.ind == Some(p))) {
        Some(parent) if depth < 32 => layer_matrix(layers, parent, t, depth + 1).pre_concat(own),
        _ => own,
    }
}

fn render_layers(anim: &Anim, layers: &[Layer], t: f32) -> Node {
    let mut out = Vec::new();
    // The first layer is on top: draw from the last one up.
    for l in layers.iter().rev() {
        if t < l.ip || t >= l.op {
            continue;
        }
        let local = (t - l.st) / l.stretch;
        let content = match l.ty {
            4 => shapes_node(&l.shapes, local, &[]),
            1 => match l.solid {
                Some((c, w, h)) => crate::node::rect(0.0, 0.0, w, h).fill(c),
                None => Node::Empty,
            },
            0 => match l.ref_id.as_ref().and_then(|id| anim.assets.get(id)) {
                Some(sub) => {
                    let n = render_layers(anim, sub, local);
                    if l.size.0 > 0.0 && l.size.1 > 0.0 { n.clip_rect(0.0, 0.0, l.size.0, l.size.1, 0.0) } else { n }
                }
                None => Node::Empty,
            },
            _ => Node::Empty,
        };
        if matches!(content, Node::Empty) {
            continue;
        }
        out.push(Node::Group { children: vec![content], transform: layer_matrix(layers, l, t, 0), opacity: l.ks.opacity(t) });
    }
    group(out)
}

fn color(c: &Prop, o: &Prop, t: f32) -> Color {
    let v = c.at(t);
    let ch = |i: usize| (v.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::rgb(ch(0), ch(1), ch(2)).with_alpha(o.get(t, 0, 100.0) / 100.0)
}

fn geometry(item: &Item, t: f32) -> Option<tiny_skia::Path> {
    match item {
        Item::Rect { p, s, r } => {
            let (cx, cy, w, h) = (p.get(t, 0, 0.0), p.get(t, 1, 0.0), s.get(t, 0, 0.0), s.get(t, 1, 0.0));
            crate::render::shape_path(&Shape::Rect { x: cx - w / 2.0, y: cy - h / 2.0, w, h, radius: r.get(t, 0, 0.0) })
        }
        Item::Ellipse { p, s } => {
            let (cx, cy, w, h) = (p.get(t, 0, 0.0), p.get(t, 1, 0.0), s.get(t, 0, 0.0), s.get(t, 1, 0.0));
            PathBuilder::from_oval(tiny_skia::Rect::from_xywh(cx - w / 2.0, cy - h / 2.0, w.max(1e-3), h.max(1e-3))?)
        }
        Item::Path(ks) => {
            let v = ks.at(t);
            if v.len() < 7 {
                return None;
            }
            let closed = v[0] > 0.5;
            let pts: Vec<&[f32]> = v[1..].chunks_exact(6).collect();
            let mut pb = PathBuilder::new();
            pb.move_to(pts[0][0], pts[0][1]);
            let n = pts.len();
            let segs = if closed { n } else { n - 1 };
            for k in 0..segs {
                let (a, b) = (pts[k], pts[(k + 1) % n]);
                pb.cubic_to(a[0] + a[4], a[1] + a[5], b[0] + b[2], b[1] + b[3], b[0], b[1]);
            }
            if closed {
                pb.close();
            }
            pb.finish()
        }
        _ => None,
    }
}

fn trimmed(p: tiny_skia::Path, trim: Option<(f32, f32, f32)>) -> Option<tiny_skia::Path> {
    let Some((s, e, o)) = trim else { return Some(p) };
    let (mut a, mut b) = (s.min(e) / 100.0, s.max(e) / 100.0);
    if b - a >= 1.0 {
        return Some(p);
    }
    if b - a <= 0.0 {
        return None;
    }
    let shift = (o / 360.0).rem_euclid(1.0);
    a += shift;
    b += shift;
    if a >= 1.0 {
        a -= 1.0;
        b -= 1.0;
    }
    if b <= 1.0 {
        return crate::paths::trim_path(&p, a, b);
    }
    // Wraps past the end: two pieces.
    let mut pb = PathBuilder::new();
    for piece in [crate::paths::trim_path(&p, a, 1.0), crate::paths::trim_path(&p, 0.0, b - 1.0)].into_iter().flatten() {
        pb.push_path(&piece);
    }
    pb.finish()
}

/// Draw the shape items of one group. `inherited` are styles from enclosing groups that
/// also apply to this group's geometry (they sit lower in their own list).
fn shapes_node(items: &[Item], t: f32, inherited: &[Item]) -> Node {
    let trim = items.iter().find_map(|i| match i {
        Item::Trim { s, e, o } => Some((s.get(t, 0, 0.0), e.get(t, 0, 100.0), o.get(t, 0, 0.0))),
        _ => None,
    });
    let geo: Vec<(usize, tiny_skia::Path)> = items.iter().enumerate().filter_map(|(k, i)| Some((k, trimmed(geometry(i, t)?, trim)?))).collect();
    let combined = |upto: usize| -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        for (_, p) in geo.iter().filter(|(k, _)| *k < upto) {
            pb.push_path(p);
        }
        pb.finish()
    };
    let styled = |path: tiny_skia::Path, style: &Item| -> Node {
        match style {
            Item::Fill { c, o } => Node::Shape { shape: Shape::Path(path), fill: Some(color(c, o, t).into()), stroke: None },
            Item::Stroke { c, o, w } => Node::Shape { shape: Shape::Path(path), fill: None, stroke: Some((color(c, o, t).into(), w.get(t, 0, 1.0))) },
            _ => Node::Empty,
        }
    };
    let mut out = Vec::new();
    // Inherited styles are below everything in this group.
    for st in inherited.iter().rev() {
        if let Some(p) = combined(usize::MAX) {
            out.push(styled(p, st));
        }
    }
    for (k, item) in items.iter().enumerate().rev() {
        match item {
            Item::Group(sub) => {
                let mut inh: Vec<Item> = items[k + 1..].iter().filter(|i| i.is_style()).cloned().collect();
                inh.extend(inherited.iter().cloned());
                let tr = sub.iter().find_map(|i| match i {
                    Item::Transform(x) => Some(x),
                    _ => None,
                });
                let n = shapes_node(sub, t, &inh);
                out.push(match tr {
                    Some(x) => Node::Group { children: vec![n], transform: x.matrix(t), opacity: x.opacity(t) },
                    None => n,
                });
            }
            s if s.is_style() => {
                if let Some(p) = combined(k) {
                    out.push(styled(p, s));
                }
            }
            _ => {}
        }
    }
    group(out)
}

/// The Lottie frame for `ctx` (time relative to the nearest `Sequence`), looping, scaled into
/// the box (x, y, w, h).
pub fn lottie(l: &Lottie, ctx: &Ctx, x: f32, y: f32, w: f32, h: f32) -> Node {
    lottie_with(l, ctx, x, y, w, h, LoopBehavior::Loop, 1.0)
}

/// Like [`lottie`] with a [`LoopBehavior`] and playback rate.
#[allow(clippy::too_many_arguments)]
pub fn lottie_with(l: &Lottie, ctx: &Ctx, x: f32, y: f32, w: f32, h: f32, behavior: LoopBehavior, playback_rate: f32) -> Node {
    let a = &l.anim;
    let len = (a.op - a.ip).max(1e-3);
    let mut t = ctx.time() * playback_rate * a.fps;
    if t >= len {
        match behavior {
            LoopBehavior::Loop => t = t.rem_euclid(len),
            LoopBehavior::PauseAfterFinish => t = len - 1e-3,
            LoopBehavior::UnmountAfterFinish => return Node::Empty,
        }
    }
    let ts = Transform::from_translate(x, y).pre_scale(w / a.width, h / a.height);
    Node::Group { children: vec![l.frame(a.ip + t.max(0.0))], transform: ts, opacity: 1.0 }.clip_rect(x, y, w, h, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANIM: &str = r#"{"v":"5.7.0","fr":30,"ip":0,"op":60,"w":100,"h":100,"layers":[
      {"ty":4,"ind":1,"ip":0,"op":60,"st":0,"ks":{
         "p":{"a":1,"k":[{"t":0,"s":[20,50],"o":{"x":0,"y":0},"i":{"x":1,"y":1}},{"t":30,"s":[80,50]}]},
         "a":{"k":[0,0]},"s":{"k":[100,100]},"r":{"k":0},"o":{"k":100}},
       "shapes":[{"ty":"gr","it":[
          {"ty":"el","p":{"k":[0,0]},"s":{"k":[20,20]}},
          {"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100}},
          {"ty":"tr","p":{"k":[0,0]},"a":{"k":[0,0]},"s":{"k":[100,100]},"r":{"k":0},"o":{"k":100}}]}]}]}"#;

    fn draw_at(l: &Lottie, frame: f32) -> tiny_skia::Pixmap {
        let mut pm = tiny_skia::Pixmap::new(100, 100).unwrap();
        let ctx = Ctx { frame: 0, global_frame: 0, sub: 0.0, fps: 30.0, width: 100, height: 100, duration: 60, props: Default::default() };
        crate::render::draw(&l.frame(frame), &mut pm, Transform::identity(), 1.0, &ctx);
        pm
    }

    #[test]
    fn keyframes_move_the_layer() {
        let l = Lottie::from_json(ANIM).unwrap();
        assert_eq!(l.duration_in_frames(30.0), 60);
        assert_eq!(draw_at(&l, 0.0).pixel(20, 50).unwrap().red(), 255);
        let mid = draw_at(&l, 15.0);
        assert_eq!(mid.pixel(50, 50).unwrap().red(), 255, "linear halfway");
        assert_eq!(mid.pixel(20, 50).unwrap().alpha(), 0);
        assert_eq!(draw_at(&l, 45.0).pixel(80, 50).unwrap().red(), 255, "holds the last value");
    }

    #[test]
    fn easing_and_trim() {
        assert!((cubic_bezier(0.0, 0.0, 1.0, 1.0, 0.3) - 0.3).abs() < 1e-3);
        let ease_in = cubic_bezier(0.42, 0.0, 1.0, 1.0, 0.5);
        assert!(ease_in < 0.4, "{ease_in}");
        let p = PathBuilder::from_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, 10.0, 10.0).unwrap());
        let half = trimmed(p.clone(), Some((0.0, 50.0, 0.0))).unwrap();
        assert!((crate::paths::path_length(&half) - 20.0).abs() < 0.5);
        let wrapped = trimmed(p, Some((0.0, 50.0, 270.0))).unwrap();
        assert!((crate::paths::path_length(&wrapped) - 20.0).abs() < 0.5);
    }
}
