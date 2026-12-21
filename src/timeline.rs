//! Kumpulkan `Sequence` di sebuah komposisi untuk timeline Studio.
//!
//! Pohon node dievaluasi (tanpa dirender) di setiap frame sampel; setiap
//! `Sequence` yang ditemui dicatat dengan posisi absolutnya. Sequence di dalam
//! `loop_sequence`/`freeze` (waktu dipetakan ulang) tidak ditelusuri.

use std::collections::HashMap;
use std::sync::Arc;

use rayon::prelude::*;

use crate::node::Node;
use crate::project::Composition;
use crate::render::sequence_ctx;
use crate::Ctx;

/// Satu baris timeline.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SequenceInfo {
    /// Frame absolut mulai.
    pub from: i64,
    /// Durasi (frame), sudah dipotong ke akhir induknya/komposisi.
    pub duration: i64,
    /// Kedalaman (0 = langsung di komposisi).
    pub depth: usize,
    pub name: Option<String>,
}

/// Batas jumlah frame yang dievaluasi.
const MAX_SAMPLES: i64 = 3000;

fn walk(node: &Node, ctx: &Ctx, offset: i64, end: i64, depth: usize, out: &mut Vec<SequenceInfo>) {
    match node {
        Node::Group { children, .. } => children.iter().for_each(|c| walk(c, ctx, offset, end, depth, out)),
        Node::Effect { child, .. } => walk(child, ctx, offset, end, depth, out),
        Node::Mask { child, mask, .. } => {
            walk(child, ctx, offset, end, depth, out);
            walk(mask, ctx, offset, end, depth, out);
        }
        Node::Sequence { from, duration, component, name } => {
            let start = offset + from;
            let stop = match duration {
                Some(d) => (start + d).min(end),
                None => end,
            };
            if stop > start {
                out.push(SequenceInfo { from: start, duration: stop - start, depth, name: name.as_deref().map(String::from) });
            }
            if let Some(c) = sequence_ctx(ctx, *from, *duration) {
                let child = component(&c);
                walk(&child, &c, start, stop, depth + 1, out);
            }
        }
        _ => {}
    }
}

/// Semua sequence di komposisi `c` (yang sudah di-[`Composition::resolve`]).
pub fn collect(c: &Composition, props: &Arc<HashMap<String, String>>) -> Vec<SequenceInfo> {
    let step = (c.duration / MAX_SAMPLES).max(1);
    let frames: Vec<i64> = (0..c.duration).step_by(step as usize).collect();
    let mut all: Vec<SequenceInfo> = frames
        .par_iter()
        .flat_map_iter(|&f| {
            let ctx = Ctx { frame: f, global_frame: f, fps: c.fps, width: c.width, height: c.height, duration: c.duration, props: props.clone() };
            let node = (c.component)(&ctx);
            let mut out = Vec::new();
            walk(&node, &ctx, 0, c.duration, 0, &mut out);
            out
        })
        .collect();
    all.sort();
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{group, sequence, Series};
    use crate::transitions::{Presentation, TransitionSeries};

    #[test]
    fn finds_nested_and_named() {
        let c = Composition::new("t", 10, 10, 30.0, 100, |_| {
            group([
                Series::new().then_named("A", 40, |_| sequence(5, 10, |_| Node::Empty).named("dalam")).then(60, |_| Node::Empty).build(),
                TransitionSeries::new().then_named("X", 50, |_| Node::Empty).transition(Presentation::fade(), 10).then_named("Y", 60, |_| Node::Empty).build(),
            ])
        });
        let (c, p) = c.resolve(&HashMap::new()).unwrap();
        let t = collect(&c, &p);
        let find = |n: &str| t.iter().find(|s| s.name.as_deref() == Some(n)).cloned().unwrap();
        assert_eq!(find("A"), SequenceInfo { from: 0, duration: 40, depth: 0, name: Some("A".into()) });
        assert_eq!(find("dalam"), SequenceInfo { from: 5, duration: 10, depth: 1, name: Some("dalam".into()) });
        assert_eq!((find("X").from, find("Y").from, find("Y").duration), (0, 40, 60));
        // Sequence tanpa nama tetap ada.
        assert!(t.iter().any(|s| s.name.is_none() && s.from == 40 && s.duration == 60));
    }
}
