//! d3-force style layout like Foam's graph, except notes only push and pull inside their own directory

use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

pub struct Dir {
    pub web: usize,
    /// Empty for the web's root.
    pub name: String,
    pub parent: Option<usize>,
    /// Grows with nesting depth so a parent's outline stays outside its children's.
    pub pad: f32,
    centre: [f32; 2],
}

/// What the graph sliders set.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Forces {
    /// Resting length of a link.
    pub link: f32,
    pub repel: f32,
    /// Pull towards the middle of the folder.
    pub gravity: f32,
    /// Idle sway, 0 = stand still once settled.
    pub drift: f32,
}

impl Default for Forces {
    fn default() -> Forces {
        Forces { link: 60.0, repel: 180.0, gravity: 0.04, drift: 1.0 }
    }
}

impl Forces {
    /// Four numbers on a line, as `line` writes them.
    pub fn parse(s: &str) -> Option<Forces> {
        let v: Vec<f32> = s.split_whitespace().map_while(|x| x.parse().ok()).filter(|x: &f32| x.is_finite()).collect();
        (v.len() == 4).then(|| Forces {
            link: v[0].clamp(20.0, 200.0),
            repel: v[1].clamp(40.0, 600.0),
            gravity: v[2].clamp(0.01, 0.2),
            drift: v[3].clamp(0.0, 5.0),
        })
    }

    pub fn line(&self) -> String {
        format!("{} {} {} {}", self.link, self.repel, self.gravity, self.drift)
    }
}

pub struct Layout {
    pub f: Forces,
    /// Clock of the idle sway, in steps.
    t: f32,
    pub pos: Vec<[f32; 2]>,
    vel: Vec<[f32; 2]>,
    pub edges: Vec<(usize, usize)>,
    pub deg: Vec<usize>,
    alpha: f32,
    /// Dragged node: forces skip it and it keeps the sim warm.
    pub fixed: Option<usize>,
    pub group: Vec<usize>,
    pub dir: Vec<usize>,
    /// Parents before children, sorted by path.
    pub dirs: Vec<Dir>,
    members: Vec<Vec<usize>>,
    /// Per web: centre and half-size of the box its bubble should fill (zero when empty).
    pub centre: Vec<[f32; 2]>,
    pub half: Vec<[f32; 2]>,
}

const ALPHA_MIN: f32 = 0.002;
const ALPHA_DECAY: f32 = 0.0228; // d3 default: cools from 1 to ALPHA_MIN in ~300 steps
/// With idle sway on, the forces never cool below this, so the notes hold their shape.
const ALPHA_IDLE: f32 = 0.05;
const FRICTION: f32 = 0.4;
/// Leaf directory padding, plus PAD_STEP per nesting level below it.
const PAD: f32 = 22.0;
const PAD_STEP: f32 = 14.0;
const GAP_DIR: f32 = 14.0;
const GAP_WEB: f32 = 50.0;

// where gravity and repulsion balance out
fn spread(n: usize, f: Forces) -> f32 {
    // long links stretch a clump past that
    (f.repel * n.saturating_sub(1) as f32 / f.gravity).sqrt() * (f.link / 60.0).max(1.0) + 12.0
}

// biggest first, each on the first sunflower spiral point with room
fn pack(h: &[[f32; 2]], gap: f32) -> (Vec<[f32; 2]>, [f32; 2]) {
    let mut order: Vec<usize> = (0..h.len()).collect();
    order.sort_by(|&a, &b| (h[b][0] * h[b][1]).total_cmp(&(h[a][0] * h[a][1])));
    let mut out = vec![[0.0; 2]; h.len()];
    for (x, &i) in order.iter().enumerate() {
        out[i] = (0..)
            .map(|k: u32| {
                let (d, a) = (6.0 * (k as f32).sqrt(), k as f32 * 2.399_963);
                [d * a.cos(), d * a.sin()]
            })
            .find(|p| {
                order[..x].iter().all(|&j| (0..2).any(|d| (p[d] - out[j][d]).abs() >= h[i][d] + h[j][d] + gap))
            })
            .unwrap();
    }
    // furthest reach along axis d, s = 1 for +, -1 for -
    let ext = |d: usize, s: f32| (0..h.len()).map(|i| s * out[i][d] + h[i][d]).fold(f32::NEG_INFINITY, f32::max);
    let (lo, hi) = ([ext(0, -1.0), ext(1, -1.0)], [ext(0, 1.0), ext(1, 1.0)]);
    let out = out.iter().map(|p| [p[0] - (hi[0] - lo[0]) / 2.0, p[1] - (hi[1] - lo[1]) / 2.0]).collect();
    (out, [(hi[0] + lo[0]) / 2.0, (hi[1] + lo[1]) / 2.0])
}

impl Layout {
    pub fn new(nodes: Vec<(usize, String)>, edges: Vec<(usize, usize)>) -> Layout {
        Layout::with(nodes, edges, Forces::default())
    }

    pub fn with(nodes: Vec<(usize, String)>, edges: Vec<(usize, usize)>, f: Forces) -> Layout {
        let n = nodes.len();
        // every dir and its ancestors, case-insensitive, so a prefix sorts first
        let mut names: BTreeMap<(usize, String), String> = BTreeMap::new();
        for (w, d) in &nodes {
            let mut p = d.as_str();
            loop {
                names.entry((*w, p.to_lowercase())).or_insert_with(|| p.to_string());
                if p.is_empty() {
                    break;
                }
                p = p.rsplit_once('/').map_or("", |(a, _)| a);
            }
        }
        let keys: Vec<(usize, String)> = names.keys().cloned().collect();
        let id = |w: usize, p: &str| keys.binary_search(&(w, p.to_lowercase())).unwrap();
        let mut dirs: Vec<Dir> = names
            .iter()
            .map(|((w, _), p)| Dir {
                web: *w,
                name: p.rsplit('/').next().unwrap_or("").to_string(),
                parent: (!p.is_empty()).then(|| id(*w, p.rsplit_once('/').map_or("", |(a, _)| a))),
                pad: PAD,
                centre: [0.0; 2],
            })
            .collect();
        let dir: Vec<usize> = nodes.iter().map(|(w, d)| id(*w, d)).collect();
        let mut members = vec![vec![]; dirs.len()];
        for (i, &d) in dir.iter().enumerate() {
            members[d].push(i);
        }
        let mut kids = vec![vec![]; dirs.len()];
        for d in 0..dirs.len() {
            if let Some(p) = dirs[d].parent {
                kids[p].push(d);
            }
        }

        // bottom up: pack own notes and child bubbles, keep the offsets
        let mut off = vec![[0.0; 2]; dirs.len()]; // from the parent's spot
        let mut own = vec![[0.0; 2]; dirs.len()]; // own notes, from this directory's spot
        let mut reach = vec![[0.0; 2]; dirs.len()]; // bubble half-size around this dir's spot
        for d in (0..dirs.len()).rev() {
            let lift = kids[d].iter().map(|&k| (dirs[k].pad - PAD) / PAD_STEP + 1.0).fold(0.0, f32::max);
            dirs[d].pad = PAD + PAD_STEP * lift;
            let mut r: Vec<[f32; 2]> = kids[d].iter().map(|&k| reach[k]).collect();
            let has_own = !members[d].is_empty();
            if has_own {
                r.push([spread(members[d].len(), f); 2]);
            }
            let (p, out) = pack(&r, GAP_DIR);
            for (&k, &o) in kids[d].iter().zip(&p) {
                off[k] = o;
            }
            if has_own {
                own[d] = p[p.len() - 1];
            }
            reach[d] = out.map(|e| e + dirs[d].pad);
        }
        let webs = nodes.iter().map(|&(w, _)| w + 1).max().unwrap_or(0);
        let roots: Vec<usize> = (0..dirs.len()).filter(|&d| dirs[d].parent.is_none()).collect();
        let (spots, _) = pack(&roots.iter().map(|&d| reach[d]).collect::<Vec<_>>(), GAP_WEB);
        let (mut centre, mut half) = (vec![[0.0; 2]; webs], vec![[0.0; 2]; webs]);
        let mut spot = vec![[0.0; 2]; dirs.len()];
        for (&d, &s) in roots.iter().zip(&spots) {
            spot[d] = s;
            centre[dirs[d].web] = s;
            half[dirs[d].web] = reach[d];
        }
        for d in 0..dirs.len() {
            if let Some(p) = dirs[d].parent {
                spot[d] = [spot[p][0] + off[d][0], spot[p][1] + off[d][1]];
            }
            dirs[d].centre = [spot[d][0] + own[d][0], spot[d][1] + own[d][1]];
        }

        // fixed seed per directory so the same folders give the same picture
        let mut pos = vec![[0.0; 2]; n];
        for (d, m) in members.iter().enumerate() {
            let c = dirs[d].centre;
            for (k, &i) in m.iter().enumerate() {
                let r = 20.0 * (k as f32 + 0.5).sqrt();
                let a = k as f32 * 2.399_963; // golden angle
                pos[i] = [c[0] + r * a.cos(), c[1] + r * a.sin()];
            }
        }
        let mut deg = vec![0; n];
        for &(a, b) in &edges {
            deg[a] += 1;
            deg[b] += 1;
        }
        let group = nodes.iter().map(|&(w, _)| w).collect();
        Layout { f, t: 0.0, pos, vel: vec![[0.0; 2]; n], edges, deg, alpha: 1.0, fixed: None, group, dir, dirs, members, centre, half }
    }

    pub fn moving(&self) -> bool {
        self.alpha > ALPHA_MIN || self.fixed.is_some()
    }

    pub fn reheat(&mut self, alpha: f32) {
        self.alpha = self.alpha.max(alpha);
    }

    // new nodes start next to a neighbour that already has a spot
    pub fn carry(&mut self, old: &Layout, old_of: impl Fn(usize) -> Option<usize>) {
        let map: Vec<Option<usize>> = (0..self.pos.len()).map(old_of).collect();
        self.t = old.t;
        for (i, m) in map.iter().enumerate() {
            if let Some(j) = *m {
                self.pos[i] = old.pos[j];
                self.vel[i] = old.vel[j];
            }
        }
        for i in (0..map.len()).filter(|&i| map[i].is_none()) {
            let placed = self.edges.iter().find_map(|&(a, b)| match (a == i, b == i) {
                (true, _) if map[b].is_some() => Some(b),
                (_, true) if map[a].is_some() => Some(a),
                _ => None,
            });
            if let Some(nb) = placed.filter(|&nb| self.dir[nb] == self.dir[i]) {
                let a = i as f32 * 2.399_963;
                self.pos[i] = [self.pos[nb][0] + 20.0 * a.cos(), self.pos[nb][1] + 20.0 * a.sin()];
            }
        }
        let same = map.len() == old.pos.len() && map.iter().all(Option::is_some) && {
            let mut e: Vec<_> = self.edges.iter().map(|&(a, b)| norm(map[a].unwrap(), map[b].unwrap())).collect();
            let mut o: Vec<_> = old.edges.iter().map(|&(a, b)| norm(a, b)).collect();
            e.sort_unstable();
            o.sort_unstable();
            e == o
        };
        self.alpha = if same { old.alpha } else { old.alpha.max(0.3) };
    }

    pub fn step(&mut self) {
        let n = self.pos.len();
        let f = self.f;
        let sway = f.drift > 0.0 && self.fixed.is_none();
        let a = if sway { self.alpha.max(ALPHA_IDLE) } else { self.alpha };
        self.t += 0.012;
        // TODO: O(n^2) repulsion, but never across directories. fine for a couple thousand notes
        // (step_cost), Barnes-Hut if it gets slow
        for m in &self.members {
            for (x, &i) in m.iter().enumerate() {
                for &j in &m[x + 1..] {
                    let (mut dx, mut dy) = (self.pos[j][0] - self.pos[i][0], self.pos[j][1] - self.pos[i][1]);
                    if dx.abs() + dy.abs() < 1e-6 {
                        (dx, dy) = (0.01 * (j - i) as f32, 0.01);
                    }
                    let w = f.repel * a / (dx * dx + dy * dy).max(1.0);
                    self.vel[i][0] -= dx * w;
                    self.vel[i][1] -= dy * w;
                    self.vel[j][0] += dx * w;
                    self.vel[j][1] += dy * w;
                }
            }
        }
        // cross-directory links are drawn but don't pull, the directory decides where a note sits
        for &(s, t) in self.edges.iter().filter(|&&(s, t)| self.dir[s] == self.dir[t]) {
            let dx = self.pos[t][0] + self.vel[t][0] - self.pos[s][0] - self.vel[s][0];
            let dy = self.pos[t][1] + self.vel[t][1] - self.pos[s][1] - self.vel[s][1];
            let l = (dx * dx + dy * dy).sqrt().max(1e-3);
            let (ds, dt) = (self.deg[s] as f32, self.deg[t] as f32);
            let k = (l - f.link) / l * a / ds.min(dt);
            let bias = ds / (ds + dt);
            self.vel[t][0] -= dx * k * bias;
            self.vel[t][1] -= dy * k * bias;
            self.vel[s][0] += dx * k * (1.0 - bias);
            self.vel[s][1] += dy * k * (1.0 - bias);
        }
        for i in 0..n {
            if self.fixed == Some(i) {
                self.vel[i] = [0.0; 2];
                continue;
            }
            let c = self.dirs[self.dir[i]].centre;
            // every note on its own slow loop
            let (t, k) = (self.t, i as f32);
            let push = if sway { [(t + k * 2.4).sin(), (t * 0.8 + k * 1.3).cos()] } else { [0.0; 2] };
            for d in 0..2 {
                self.vel[i][d] += push[d] * 0.04 * f.drift;
                self.vel[i][d] = (self.vel[i][d] - (self.pos[i][d] - c[d]) * f.gravity * a) * (1.0 - FRICTION);
                self.pos[i][d] += self.vel[i][d];
            }
        }
        let target = if self.fixed.is_some() { 0.3 } else { 0.0 };
        self.alpha += (target - self.alpha) * ALPHA_DECAY;
    }

    /// Path of a directory inside its web, "" for the root.
    pub fn path(&self, d: usize) -> String {
        let mut names: Vec<&str> = std::iter::successors(Some(d), |&x| self.dirs[x].parent).map(|x| self.dirs[x].name.as_str()).filter(|n| !n.is_empty()).collect();
        names.reverse();
        names.join("/")
    }

    /// Innermost bubble around `p`.
    pub fn dir_at(&self, p: [f32; 2]) -> Option<usize> {
        let hulls = self.hulls();
        // parents sort before children, so the last hit is the deepest
        (0..self.dirs.len()).rev().find(|&d| inside(&bubble(&hulls[d], self.dirs[d].pad), p))
    }

    /// For a click outside every bubble.
    pub fn nearest_web(&self, p: [f32; 2]) -> usize {
        let d = |w: usize| (self.centre[w][0] - p[0]).hypot(self.centre[w][1] - p[1]);
        (0..self.centre.len()).filter(|&w| self.half[w][0] > 0.0).min_by(|&a, &b| d(a).total_cmp(&d(b))).unwrap_or(0)
    }

    /// Per directory, subdirectory notes included.
    pub fn hulls(&self) -> Vec<Vec<[f32; 2]>> {
        let mut pts: Vec<Vec<[f32; 2]>> = self.members.iter().map(|m| m.iter().map(|&i| self.pos[i]).collect()).collect();
        let mut out = vec![vec![]; self.dirs.len()];
        for d in (0..self.dirs.len()).rev() {
            let h = hull(std::mem::take(&mut pts[d]));
            if let Some(p) = self.dirs[d].parent {
                pts[p].extend_from_slice(&h);
            }
            out[d] = h;
        }
        out
    }
}

/// Convex polygon, either winding.
fn inside(poly: &[[f32; 2]], p: [f32; 2]) -> bool {
    let side = |i: usize| {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    poly.len() >= 3 && ((0..poly.len()).all(|i| side(i) >= 0.0) || (0..poly.len()).all(|i| side(i) <= 0.0))
}

fn norm(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// CCW (y up), no collinear points. Degenerate input gives 0-2 points.
pub fn hull(mut p: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut h: Vec<[f32; 2]> = Vec::with_capacity(p.len() + 1);
    for &q in &p {
        while h.len() >= 2 && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
            h.pop();
        }
        h.push(q);
    }
    let lower = h.len() + 1;
    for &q in p.iter().rev().skip(1) {
        while h.len() >= lower && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
            h.pop();
        }
        h.push(q);
    }
    h.pop();
    h
}

/// Hull grown by `pad` with round corners (1 point = circle, 2 = capsule).
pub fn bubble(h: &[[f32; 2]], pad: f32) -> Vec<[f32; 2]> {
    let n = h.len();
    let normal = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).atan2(b[1] - a[1]); // outward normal
    let mut out = Vec::new();
    for i in 0..n {
        let (prev, cur, next) = (h[(i + n - 1) % n], h[i], h[(i + 1) % n]);
        let (a0, sweep) = match n {
            1 => (0.0, TAU),
            2 => (normal(prev, cur), PI),
            _ => {
                let a0 = normal(prev, cur);
                let s = (normal(cur, next) - a0).rem_euclid(TAU);
                (a0, if s > PI { 0.0 } else { s })
            }
        };
        let steps = (sweep * 6.0).ceil().max(1.0) as usize;
        let last = if n == 1 { steps - 1 } else { steps };
        for k in 0..=last {
            let a = a0 + sweep * k as f32 / steps as f32;
            out.push([cur[0] + pad * a.cos(), cur[1] + pad * a.sin()]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring() -> Vec<(usize, usize)> {
        vec![(0, 1), (1, 2), (2, 0), (3, 4), (5, 6), (6, 7), (7, 5), (0, 7)]
    }

    fn flat(n: usize) -> Vec<(usize, String)> {
        vec![(0, String::new()); n]
    }

    fn settle(l: &mut Layout) -> usize {
        l.f.drift = 0.0;
        (0..2000).take_while(|_| {
            l.step();
            l.moving()
        }).count()
    }

    fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
        (a[0] - b[0]).hypot(a[1] - b[1])
    }

    /// CCW convex polygon, on the edge counts as inside.
    fn inside(poly: &[[f32; 2]], p: [f32; 2]) -> bool {
        (0..poly.len()).all(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) >= -1e-3
        })
    }

    #[test]
    fn layout_settles() {
        let mut l = Layout::new(flat(8), ring());
        assert!(settle(&mut l) < 1000);
        assert!(l.pos.iter().all(|p| p[0].is_finite() && p[1].is_finite()));
        for &(a, b) in &l.edges {
            let d = dist(l.pos[a], l.pos[b]);
            assert!(d < 2.5 * l.f.link, "edge {a}-{b} is {d} long");
        }
        let mut again = Layout::new(flat(8), ring());
        settle(&mut again);
        assert_eq!(l.pos, again.pos, "deterministic");
    }

    #[test]
    fn cluster_radius_estimate() {
        // lopsided directories
        let sizes = [400, 12, 60, 1, 2, 3, 5, 20];
        let (mut nodes, mut edges) = (vec![], vec![]);
        for (g, &n) in sizes.iter().enumerate() {
            let base = nodes.len();
            nodes.extend(std::iter::repeat_n((0, format!("d{g}")), n));
            if g < 3 {
                edges.extend((1..n).map(|k| (base + k - 1, base + k)));
                edges.extend((7..n).step_by(7).map(|k| (base + k / 3, base + k)));
            }
        }
        let mut l = Layout::new(nodes, edges);
        settle(&mut l);
        for d in 0..l.dirs.len() {
            let c = l.dirs[d].centre;
            let far = l.members[d].iter().map(|&i| dist(l.pos[i], c)).fold(0.0, f32::max);
            let est = spread(l.members[d].len(), l.f);
            println!("dir {}: {} nodes, spread {far:.0}, estimate {est:.0}", l.dirs[d].name, l.members[d].len());
            assert!(far <= est, "dir {d} spreads past its estimate");
        }
    }

    #[test]
    fn directories_clump() {
        // repo-like nesting, no links
        let dirs = ["", "docs", "docs/guide", "docs/api", "docs/api/v2", "src", "src/util", "a", "b", "c"];
        let mut nodes = vec![];
        for (k, d) in dirs.iter().enumerate() {
            nodes.extend(std::iter::repeat_n((0, d.to_string()), 3 + (k * 7) % 11));
        }
        nodes.extend(std::iter::repeat_n((1, String::new()), 9));
        let mut l = Layout::new(nodes.clone(), vec![]);
        settle(&mut l);
        let ids: Vec<usize> = (0..l.dirs.len()).filter(|&d| !l.members[d].is_empty()).collect();
        let centroid = |d: usize| {
            let m = &l.members[d];
            let s = m.iter().fold([0.0; 2], |s, &i| [s[0] + l.pos[i][0], s[1] + l.pos[i][1]]);
            [s[0] / m.len() as f32, s[1] / m.len() as f32]
        };
        for i in 0..l.pos.len() {
            let own = dist(l.pos[i], centroid(l.dir[i]));
            for &d in ids.iter().filter(|&&d| d != l.dir[i]) {
                assert!(own < dist(l.pos[i], centroid(d)), "note {i} is nearer to dir {}", l.dirs[d].name);
            }
        }
        // siblings hold none of each other's notes
        let hulls = l.hulls();
        let under = |i: usize, d: usize| std::iter::successors(Some(l.dir[i]), |&x| l.dirs[x].parent).any(|x| x == d);
        for a in 0..l.dirs.len() {
            for b in (0..l.dirs.len()).filter(|&b| b != a && l.dirs[b].parent == l.dirs[a].parent) {
                let poly = bubble(&hulls[a], l.dirs[a].pad);
                for i in (0..l.pos.len()).filter(|&i| under(i, b)) {
                    assert!(!inside(&poly, l.pos[i]), "bubble {} holds a note of {}", l.dirs[a].name, l.dirs[b].name);
                }
            }
        }
        let mut again = Layout::new(nodes, vec![]);
        settle(&mut again);
        assert_eq!(l.pos, again.pos, "deterministic");
    }

    #[test]
    fn folder_under_a_point() {
        let mut nodes = vec![(0, String::new()); 4];
        nodes.extend(std::iter::repeat_n((0, "docs".to_string()), 4));
        nodes.extend(std::iter::repeat_n((0, "docs/api".to_string()), 4));
        nodes.push((1, String::new()));
        let mut l = Layout::new(nodes, vec![]);
        settle(&mut l);
        let (root, docs, api) = (l.dir[0], l.dir[4], l.dir[8]);
        assert_eq!((l.path(root), l.path(docs), l.path(api)), (String::new(), "docs".into(), "docs/api".into()));
        assert_eq!(l.dir_at(l.pos[9]), Some(api), "innermost bubble wins");
        assert_eq!(l.dir_at(l.pos[5]), Some(docs));
        assert_eq!(l.dir_at(l.pos[0]), Some(root));
        assert_eq!(l.dir_at([1e6, 1e6]), None);
        assert_eq!(l.nearest_web(l.pos[12]), 1);
    }

    #[test]
    fn idle_sway_stays_close() {
        let mut l = Layout::new(flat(8), ring());
        settle(&mut l);
        // the layout freezes a bit early, with sway on it first finishes settling
        l.f.drift = 1e-6;
        (0..3000).for_each(|_| l.step());
        let home = l.pos.clone();
        l.f.drift = 1.0;
        let mut far = 0.0f32;
        for _ in 0..1500 {
            l.step();
            far = far.max((0..8).map(|i| dist(l.pos[i], home[i])).fold(0.0, f32::max));
        }
        println!("sway reaches {far:.1}");
        assert!(far > 0.5, "nothing moves");
        assert!(far < 20.0, "sway wanders off: {far}");
        assert!(!l.moving(), "sway alone does not count as settling");
        assert_eq!(Forces::parse(&l.f.line()), Some(l.f));
        assert_eq!(Forces::parse("1 2"), None);
    }

    #[test]
    fn bubble_shapes() {
        let sets: [Vec<[f32; 2]>; 5] = [
            vec![[5.0, 5.0]],
            vec![[0.0, 0.0], [10.0, 3.0]],
            vec![[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [3.0, 3.0]],
            vec![[1.0, 1.0], [1.0, 1.0]],
            (0..40).map(|k| [(k as f32 * 1.7).sin() * 50.0, (k as f32 * 2.3).cos() * 30.0]).collect(),
        ];
        for pts in sets {
            let poly = bubble(&hull(pts.clone()), 20.0);
            assert!(poly.len() >= 3 && poly.iter().all(|p| p[0].is_finite() && p[1].is_finite()));
            for &p in &pts {
                assert!(inside(&poly, p), "{p:?} outside its bubble");
                // the outline keeps about `pad` from every member
                assert!(poly.iter().all(|&q| dist(p, q) >= 19.0));
            }
        }
    }

    #[test]
    fn step_cost() {
        // run with --release for a real number
        let mut nodes = vec![];
        for i in 0..2000 {
            nodes.push((0, format!("d{}/s{}", i % 5, i % 20)));
        }
        let edges = (1..2000).step_by(3).map(|i| (i - 1, i)).collect();
        let mut l = Layout::new(nodes, edges);
        let t = std::time::Instant::now();
        for _ in 0..20 {
            l.step();
        }
        println!("layout step: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
        let t = std::time::Instant::now();
        let h = l.hulls();
        let polys: usize = h.iter().zip(&l.dirs).map(|(h, d)| bubble(h, d.pad).len()).sum();
        println!("hulls and bubbles: {:.2} ms, {polys} points", t.elapsed().as_secs_f64() * 1000.0);
        let mut one = Layout::new(flat(2000), vec![]);
        let t = std::time::Instant::now();
        for _ in 0..5 {
            one.step();
        }
        println!("layout step, 2000 notes in one directory: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / 5.0);
    }

    #[test]
    fn positions_survive_rescan() {
        let mut old = Layout::new(flat(8), ring());
        settle(&mut old);
        // rescan: reversed, new node 8 linked to old 0 (now 7)
        let rev = |i: usize| 7 - i;
        let edges = ring().into_iter().map(|(a, b)| (rev(a), rev(b))).chain([(8, 7)]).collect();
        let mut new = Layout::new(flat(9), edges);
        new.carry(&old, |i| (i < 8).then(|| rev(i)));
        for i in 0..8 {
            assert_eq!(new.pos[i], old.pos[rev(i)]);
        }
        assert!(new.moving(), "a new node reheats the layout");
        let near = dist(new.pos[8], new.pos[7]);
        assert!(near < 30.0, "new node starts beside its neighbour");

        // only reordered, so no reheat
        let mut same = Layout::new(flat(8), ring().into_iter().map(|(a, b)| (rev(b), rev(a))).collect());
        same.carry(&old, |i| Some(rev(i)));
        assert!(!same.moving());
    }
}
