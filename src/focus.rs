//! Which part of a long recording is worked on first: what's under the playhead, then
//! what the edit uses, then the rest. For its sound and its proxy.

use std::sync::Mutex;

use crate::model::{HNS, Timeline};

/// How far ahead of the playhead counts as "soon".
const AHEAD: i64 = 20 * HNS;

#[derive(Default)]
struct Ranges {
    /// Times in the file the playhead gets to next, in order.
    soon: Vec<(i64, i64)>,
    /// Times in the file the timeline's clips show, in order.
    used: Vec<(i64, i64)>,
}

#[derive(Default)]
pub struct Focus(Mutex<Ranges>);

/// Units (of `unit` time each) of `r` that aren't done, first one first.
fn first(r: &(i64, i64), unit: i64, count: usize, done: &dyn Fn(usize) -> bool) -> Option<usize> {
    let from = (r.0.max(0) / unit) as usize;
    let to = ((r.1.max(0) + unit - 1) / unit) as usize;
    (from..to.min(count)).find(|k| !done(*k))
}

impl Focus {
    /// The next of `count` units to work on after `before`, and how much it matters
    /// (0: it's played soon, 1: it's used, 2: the rest). None: all are done.
    pub fn next(&self, before: Option<usize>, unit: i64, count: usize, done: &dyn Fn(usize) -> bool) -> Option<(usize, u8)> {
        let r = self.0.lock().unwrap();
        if let Some(k) = r.soon.iter().find_map(|x| first(x, unit, count, done)) {
            return Some((k, 0));
        }
        // Carrying on from the one before is cheaper than jumping.
        let on = before.map(|b| b + 1).filter(|k| *k < count && !done(*k));
        let inside = |k: usize| r.used.iter().any(|x| x.0 < (k as i64 + 1) * unit && x.1 > k as i64 * unit);
        if let Some(k) = on.filter(|k| inside(*k)) {
            return Some((k, 1));
        }
        if let Some(k) = r.used.iter().find_map(|x| first(x, unit, count, done)) {
            return Some((k, 1));
        }
        on.or_else(|| (0..count).find(|k| !done(*k))).map(|k| (k, 2))
    }
}

/// The edit changed: note which parts of each file it uses.
pub fn edited(tl: &Timeline) {
    for (i, m) in tl.media.iter().enumerate() {
        let mut cs: Vec<_> = tl.clips.iter().filter(|c| !c.is_generated() && c.media == i).collect();
        cs.sort_by_key(|c| c.start);
        m.focus.0.lock().unwrap().used = cs.iter().map(|c| span(c.src_at(c.start), c.src_at(c.end()))).collect();
    }
}

/// The playhead is at `t`.
pub fn moved(tl: &Timeline, t: i64) {
    for (i, m) in tl.media.iter().enumerate() {
        let mut cs: Vec<_> = tl.clips.iter().filter(|c| !c.is_generated() && c.media == i && c.end() > t && c.start < t + AHEAD).collect();
        cs.sort_by_key(|c| c.start);
        m.focus.0.lock().unwrap().soon = cs.iter().map(|c| span(c.src_at(c.start.max(t)), c.src_at(c.end().min(t + AHEAD)))).collect();
    }
}

fn span(a: i64, b: i64) -> (i64, i64) {
    (a.min(b), a.max(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_needed_first_comes_first() {
        let f = Focus::default();
        *f.0.lock().unwrap() = Ranges { soon: vec![(42, 55)], used: vec![(10, 30), (42, 80)] };
        let mut done = vec![false; 10];
        let mut order = Vec::new();
        let mut last = None;
        while let Some((k, _)) = f.next(last, 10, 10, &|k| done[k]) {
            done[k] = true;
            order.push(k);
            last = Some(k);
        }
        assert_eq!(order, [4, 5, 6, 7, 1, 2, 3, 0, 8, 9]);
    }
}
