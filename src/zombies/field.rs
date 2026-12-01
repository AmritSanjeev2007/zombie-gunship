//! The objective flow field: for every heightfield sample, the cost of the
//! cheapest walk to the closest uncaptured objective, and which way to go.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use glam::Vec2;

use crate::map::Heightfield;

/// Distances and directions on the heightfield's grid. Built by a
/// multi-source Dijkstra, so following [`FlowField::direction`] from anywhere
/// leads to the nearest source, around steep ground.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowField {
    pub cols: usize,
    pub rows: usize,
    pub size: Vec2,
    /// Walking cost to the nearest source; `f32::INFINITY` if none.
    pub dist: Vec<f32>,
    /// Unit direction to walk at each sample (zero where there is nowhere to
    /// go).
    pub dir: Vec<Vec2>,
}

const NEIGHBOURS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

impl FlowField {
    /// Builds the field over `heights`. Each source is a disc `(centre,
    /// radius)`; every sample inside it costs nothing. Moving between
    /// neighbouring samples costs their distance times the average of their
    /// `walk_cost` (one per sample; empty means 1 everywhere), plus
    /// `slope_cost` times the height climbed (descending is free of the
    /// extra cost).
    pub fn build(
        heights: &Heightfield,
        sources: &[(Vec2, f32)],
        walk_cost: &[f32],
        slope_cost: f32,
    ) -> Self {
        let (cols, rows) = (heights.cols, heights.rows);
        let n = cols * rows;
        let mut dist = vec![f32::INFINITY; n];
        let mut nearest = vec![u32::MAX; n];
        // Non-negative floats order the same as their bit patterns.
        let mut heap = BinaryHeap::new();

        for (k, &(centre, radius)) in sources.iter().enumerate() {
            let mut seeded = false;
            if let Some((is, js)) =
                heights.index_range(centre - Vec2::splat(radius), centre + Vec2::splat(radius))
            {
                for j in js {
                    for i in is.clone() {
                        if heights.position(i, j).distance(centre) <= radius {
                            let idx = heights.index(i, j);
                            dist[idx] = 0.0;
                            nearest[idx] = k as u32;
                            heap.push(Reverse((0u32, idx)));
                            seeded = true;
                        }
                    }
                }
            }
            if !seeded {
                let g = heights.grid_coords(centre).round();
                let i = (g.x.max(0.0) as usize).min(cols - 1);
                let j = (g.y.max(0.0) as usize).min(rows - 1);
                let idx = heights.index(i, j);
                dist[idx] = 0.0;
                nearest[idx] = k as u32;
                heap.push(Reverse((0u32, idx)));
            }
        }

        let spacing = heights.spacing();
        while let Some(Reverse((bits, idx))) = heap.pop() {
            let d = f32::from_bits(bits);
            if d > dist[idx] {
                continue;
            }
            let (i, j) = ((idx % cols) as i32, (idx / cols) as i32);
            for (di, dj) in NEIGHBOURS {
                let (ni, nj) = (i + di, j + dj);
                if ni < 0 || nj < 0 || ni >= cols as i32 || nj >= rows as i32 {
                    continue;
                }
                let nidx = nj as usize * cols + ni as usize;
                // Walking from the neighbour towards this sample, so the climb
                // is this sample's height minus the neighbour's.
                let climb = (heights.data[idx] - heights.data[nidx]).max(0.0);
                let mut step = (Vec2::new(di as f32, dj as f32) * spacing).length();
                if !walk_cost.is_empty() {
                    step *= 0.5 * (walk_cost[idx] + walk_cost[nidx]);
                }
                let nd = d + step + slope_cost * climb;
                if nd < dist[nidx] {
                    dist[nidx] = nd;
                    nearest[nidx] = nearest[idx];
                    heap.push(Reverse((nd.to_bits(), nidx)));
                }
            }
        }

        let mut dir = vec![Vec2::ZERO; n];
        for j in 0..rows {
            for i in 0..cols {
                let idx = j * cols + i;
                if !dist[idx].is_finite() {
                    continue;
                }
                let here = heights.position(i, j);
                if dist[idx] == 0.0 {
                    let centre = sources[nearest[idx] as usize].0;
                    dir[idx] = (centre - here).normalize_or_zero();
                    continue;
                }
                // Prefer the smooth gradient; fall back to the best neighbour
                // on ridges where the two sides cancel out.
                let d = |i: usize, j: usize| dist[j * cols + i];
                let (il, ir) = (i.saturating_sub(1), (i + 1).min(cols - 1));
                let (jd, ju) = (j.saturating_sub(1), (j + 1).min(rows - 1));
                let grad = Vec2::new(
                    (d(ir, j) - d(il, j)) / ((ir - il) as f32 * spacing.x),
                    (d(i, ju) - d(i, jd)) / ((ju - jd) as f32 * spacing.y),
                );
                let mut best = (dist[idx], Vec2::ZERO);
                for (di, dj) in NEIGHBOURS {
                    let (ni, nj) = (i as i32 + di, j as i32 + dj);
                    if ni < 0 || nj < 0 || ni >= cols as i32 || nj >= rows as i32 {
                        continue;
                    }
                    let nd = dist[nj as usize * cols + ni as usize];
                    if nd < best.0 {
                        best = (nd, Vec2::new(di as f32, dj as f32).normalize());
                    }
                }
                let down = -grad;
                dir[idx] = if grad.is_finite() && down.length_squared() > 0.01 {
                    let g = down.normalize();
                    // Never step uphill in cost: blend toward the best neighbour
                    // if the gradient disagrees with it.
                    if g.dot(best.1) > 0.0 { g } else { best.1 }
                } else {
                    best.1
                };
            }
        }

        Self {
            cols,
            rows,
            size: heights.size,
            dist,
            dir,
        }
    }

    /// Per-sample walking cost that makes zombies prefer the carved roads:
    /// samples within any of the `discs` `(centre, radius)` cost 1, the rest
    /// cost `offroad`. Paint a road by passing a disc at each of its points.
    pub fn road_cost(
        heights: &Heightfield,
        discs: impl IntoIterator<Item = (Vec2, f32)>,
        offroad: f32,
    ) -> Vec<f32> {
        let mut cost = vec![offroad.max(1.0); heights.data.len()];
        for (centre, radius) in discs {
            let r = Vec2::splat(radius);
            let Some((is, js)) = heights.index_range(centre - r, centre + r) else {
                continue;
            };
            for j in js {
                for i in is.clone() {
                    if heights.position(i, j).distance_squared(centre) <= radius * radius {
                        cost[heights.index(i, j)] = 1.0;
                    }
                }
            }
        }
        cost
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.dist.is_empty()
    }

    fn coords(&self, p: Vec2) -> (usize, usize, f32, f32) {
        let spacing = self.size / Vec2::new((self.cols - 1) as f32, (self.rows - 1) as f32);
        let g = (p + self.size * 0.5) / spacing;
        let gx = g.x.clamp(0.0, (self.cols - 1) as f32);
        let gy = g.y.clamp(0.0, (self.rows - 1) as f32);
        let i0 = (gx.floor() as usize).min(self.cols - 2);
        let j0 = (gy.floor() as usize).min(self.rows - 2);
        (i0, j0, gx - i0 as f32, gy - j0 as f32)
    }

    /// Unit walking direction at a world XZ position, bilinearly blended
    /// between samples. Zero if the field is empty.
    pub fn direction(&self, p: Vec2) -> Vec2 {
        if self.cols < 2 || self.rows < 2 {
            return Vec2::ZERO;
        }
        let (i, j, tx, ty) = self.coords(p);
        let at = |i: usize, j: usize| self.dir[j * self.cols + i];
        let a = at(i, j).lerp(at(i + 1, j), tx);
        let b = at(i, j + 1).lerp(at(i + 1, j + 1), tx);
        a.lerp(b, ty).normalize_or_zero()
    }

    /// Walking cost to the nearest source from the closest sample.
    #[allow(dead_code)] // for debug views and smarter AI
    pub fn distance(&self, p: Vec2) -> f32 {
        if self.cols < 2 || self.rows < 2 {
            return f32::INFINITY;
        }
        let (i, j, tx, ty) = self.coords(p);
        let i = if tx > 0.5 { i + 1 } else { i };
        let j = if ty > 0.5 { j + 1 } else { j };
        self.dist[j * self.cols + i]
    }

    /// Moves `p` by `distance` along the field (ignoring crowding).
    #[allow(dead_code)]
    pub fn step(&self, p: Vec2, distance: f32) -> Vec2 {
        p + self.direction(p) * distance
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{MapConfig, generate};

    #[test]
    fn flat_field_points_at_the_source() {
        let heights = Heightfield::new(21, 21, Vec2::splat(20.0));
        let field = FlowField::build(&heights, &[(Vec2::new(5.0, 5.0), 1.0)], &[], 4.0);
        let d = field.direction(Vec2::new(-5.0, -5.0));
        assert!(d.dot(Vec2::ONE.normalize()) > 0.95, "{d}");
        assert_eq!(field.distance(Vec2::new(5.0, 5.0)), 0.0);
    }

    #[test]
    fn following_the_field_reaches_an_objective_on_real_maps() {
        for seed in 0..5 {
            let map = generate(&MapConfig {
                seed,
                resolution: 0.6,
                ..Default::default()
            });
            let sources: Vec<(Vec2, f32)> = map.objectives.iter().map(|o| (o.pos, 4.0)).collect();
            let field = FlowField::build(&map.heights, &sources, &[], 4.0);
            let half = map.config.size * 0.5;
            for k in 0..40 {
                let t = k as f32 / 40.0 * std::f32::consts::TAU;
                let mut p = Vec2::new(t.cos(), t.sin()) * half * 0.95;
                let mut steps = 0;
                while sources.iter().all(|(c, r)| p.distance(*c) > *r) {
                    p = field.step(p, 0.25);
                    steps += 1;
                    assert!(steps < 20_000, "seed {seed}: stuck at {p}");
                }
            }
        }
    }

    #[test]
    fn removing_a_source_changes_the_field() {
        let map = generate(&MapConfig {
            resolution: 0.6,
            ..Default::default()
        });
        let all: Vec<(Vec2, f32)> = map.objectives.iter().map(|o| (o.pos, 4.0)).collect();
        let a = FlowField::build(&map.heights, &all, &[], 4.0);
        let b = FlowField::build(&map.heights, &all[1..], &[], 4.0);
        assert_eq!(a.distance(all[0].0), 0.0);
        assert!(b.distance(all[0].0) > 0.0);
    }
}
