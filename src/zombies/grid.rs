//! A uniform spatial grid over the map, rebuilt every step with a counting
//! sort, for weapon hit tests.

use glam::Vec2;
use rayon::prelude::*;

/// Zombie indices bucketed by cell. Cell `c` holds
/// `items[start[c]..start[c + 1]]`. Positions outside the map fall into the
/// nearest edge cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpatialGrid {
    pub cell: f32,
    pub cols: usize,
    pub rows: usize,
    origin: Vec2,
    start: Vec<u32>,
    items: Vec<u32>,
    cell_of: Vec<u32>,
}

impl SpatialGrid {
    /// A grid covering a map of `size`, centred on the origin.
    pub fn new(size: Vec2, cell: f32) -> Self {
        let cell = cell.max(0.1);
        let cols = ((size.x / cell).ceil() as usize).max(1);
        let rows = ((size.y / cell).ceil() as usize).max(1);
        Self {
            cell,
            cols,
            rows,
            origin: -size * 0.5,
            start: vec![0; cols * rows + 1],
            items: Vec::new(),
            cell_of: Vec::new(),
        }
    }

    fn cell_xy(&self, p: Vec2) -> (usize, usize) {
        let g = (p - self.origin) / self.cell;
        let x = (g.x.max(0.0) as usize).min(self.cols - 1);
        let y = (g.y.max(0.0) as usize).min(self.rows - 1);
        (x, y)
    }

    /// Re-buckets every position: count per cell, prefix sum, scatter.
    pub fn rebuild(&mut self, pos: &[Vec2]) {
        let mut cell_of = std::mem::take(&mut self.cell_of);
        cell_of.resize(pos.len(), 0);
        let this = &*self;
        cell_of
            .par_iter_mut()
            .zip(pos.par_iter())
            .with_min_len(4096)
            .for_each(|(c, &p)| {
                let (x, y) = this.cell_xy(p);
                *c = (y * this.cols + x) as u32;
            });

        self.start.iter_mut().for_each(|s| *s = 0);
        for &c in &cell_of {
            self.start[c as usize + 1] += 1;
        }
        for k in 1..self.start.len() {
            self.start[k] += self.start[k - 1];
        }
        self.items.resize(pos.len(), 0);
        let mut next: Vec<u32> = self.start[..self.start.len() - 1].to_vec();
        for (i, &c) in cell_of.iter().enumerate() {
            let slot = &mut next[c as usize];
            self.items[*slot as usize] = i as u32;
            *slot += 1;
        }
        self.cell_of = cell_of;
    }

    /// Every bucketed index, in cell order. Used to reorder the horde.
    pub fn cell_order(&self) -> &[u32] {
        &self.items
    }

    /// Call after reordering the positions into [`SpatialGrid::cell_order`]:
    /// the cells keep their ranges and entry `k` is now simply index `k`,
    /// so no rebuild is needed.
    pub fn mark_reordered(&mut self) {
        self.items
            .iter_mut()
            .enumerate()
            .for_each(|(k, i)| *i = k as u32);
    }

    /// Number of indices in one cell (including dead ones not yet removed).
    pub fn count(&self, x: usize, y: usize) -> u32 {
        let c = y * self.cols + x;
        self.start[c + 1] - self.start[c]
    }

    /// World XZ position of the grid's `(0, 0)` corner.
    pub fn origin(&self) -> Vec2 {
        self.origin
    }

    /// Indices in one cell.
    pub fn cell(&self, x: usize, y: usize) -> &[u32] {
        let c = y * self.cols + x;
        &self.items[self.start[c] as usize..self.start[c + 1] as usize]
    }

    /// Calls `f` with every index whose position lies within `radius` of
    /// `centre`. Only the cells the circle overlaps are visited.
    pub fn query_circle(&self, pos: &[Vec2], centre: Vec2, radius: f32, mut f: impl FnMut(usize)) {
        if self.items.is_empty() {
            return;
        }
        let (x0, y0) = self.cell_xy(centre - Vec2::splat(radius));
        let (x1, y1) = self.cell_xy(centre + Vec2::splat(radius));
        let r2 = radius * radius;
        for y in y0..=y1 {
            for x in x0..=x1 {
                for &i in self.cell(x, y) {
                    let i = i as usize;
                    if i < pos.len() && pos[i].distance_squared(centre) <= r2 {
                        f(i);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng};

    #[test]
    fn queries_match_brute_force() {
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(3);
        let size = Vec2::new(100.0, 60.0);
        // Some points lie outside the map, to exercise the edge clamping.
        let pos: Vec<Vec2> = (0..20_000)
            .map(|_| Vec2::new(rng.random_range(-55.0..55.0), rng.random_range(-35.0..35.0)))
            .collect();
        let mut grid = SpatialGrid::new(size, 4.0);
        grid.rebuild(&pos);
        assert_eq!(grid.cell_order().len(), pos.len());
        for _ in 0..50 {
            let c = Vec2::new(rng.random_range(-60.0..60.0), rng.random_range(-40.0..40.0));
            let r = rng.random_range(0.5..15.0);
            let mut got = Vec::new();
            grid.query_circle(&pos, c, r, |i| got.push(i));
            got.sort_unstable();
            let want: Vec<usize> = (0..pos.len())
                .filter(|&i| pos[i].distance(c) <= r)
                .collect();
            assert_eq!(got, want);
        }
    }
}
