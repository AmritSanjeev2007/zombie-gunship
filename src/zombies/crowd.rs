//! Crowd pressure: a coarse density map of the horde whose gradient pushes
//! zombies out of crowded spots. Without it, the flow field funnels every
//! zombie in objective mode onto the same shortest path, single file.

use glam::Vec2;

use super::grid::SpatialGrid;

/// Zombie density on the spatial grid's cells, turned into a push direction
/// per cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CrowdField {
    pub cell: f32,
    pub cols: usize,
    pub rows: usize,
    origin: Vec2,
    excess: Vec<f32>,
    /// Push at each cell centre: minus the gradient of the excess density,
    /// scaled so that `1.0` means "as strong as walking".
    push: Vec<Vec2>,
}

impl CrowdField {
    /// Recomputes the push from the spatial grid's cell counts, so crowding
    /// costs no extra pass over the horde. Density above `comfortable`
    /// (zombies per square unit) creates pressure; `strength` scales the push
    /// from one "comfortable density per unit" of gradient.
    pub fn rebuild(&mut self, grid: &SpatialGrid, comfortable: f32, strength: f32) {
        let (cols, rows) = (grid.cols, grid.rows);
        if cols < 2 || rows < 2 {
            self.push.clear();
            return;
        }
        self.cell = grid.cell;
        self.cols = cols;
        self.rows = rows;
        self.origin = grid.origin();
        let area = self.cell * self.cell;
        let comfortable = comfortable.max(1e-3);
        self.excess.clear();
        self.excess.extend((0..cols * rows).map(|c| {
            (grid.count(c % cols, c / cols) as f32 / area - comfortable).max(0.0) / comfortable
        }));
        self.push.resize(cols * rows, Vec2::ZERO);
        let excess = |x: usize, y: usize| self.excess[y * cols + x];
        for y in 0..rows {
            for x in 0..cols {
                let (xl, xr) = (x.saturating_sub(1), (x + 1).min(cols - 1));
                let (yd, yu) = (y.saturating_sub(1), (y + 1).min(rows - 1));
                let grad = Vec2::new(
                    (excess(xr, y) - excess(xl, y)) / ((xr - xl) as f32 * self.cell),
                    (excess(x, yu) - excess(x, yd)) / ((yu - yd) as f32 * self.cell),
                );
                self.push[y * cols + x] = -grad * strength;
            }
        }
    }

    /// Push at a world XZ position, blended bilinearly between cell centres.
    pub fn push(&self, p: Vec2) -> Vec2 {
        if self.push.len() < 4 {
            return Vec2::ZERO;
        }
        let g = (p - self.origin) / self.cell - 0.5;
        let gx = g.x.clamp(0.0, (self.cols - 1) as f32);
        let gy = g.y.clamp(0.0, (self.rows - 1) as f32);
        let i = (gx.floor() as usize).min(self.cols - 2);
        let j = (gy.floor() as usize).min(self.rows - 2);
        let (tx, ty) = (gx - i as f32, gy - j as f32);
        let at = |i: usize, j: usize| self.push[j * self.cols + i];
        let a = at(i, j).lerp(at(i + 1, j), tx);
        let b = at(i, j + 1).lerp(at(i + 1, j + 1), tx);
        a.lerp(b, ty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crowd(pos: &[Vec2]) -> CrowdField {
        let mut grid = SpatialGrid::new(Vec2::splat(40.0), 2.0);
        grid.rebuild(pos);
        let mut crowd = CrowdField::default();
        crowd.rebuild(&grid, 1.0, 1.0);
        crowd
    }

    #[test]
    fn pushes_away_from_a_crowd() {
        let crowd = crowd(&vec![Vec2::new(1.0, 1.0); 500]);
        assert!(crowd.push(Vec2::new(3.5, 1.0)).x > 0.0);
        assert!(crowd.push(Vec2::new(-1.5, 1.0)).x < 0.0);
        assert!(crowd.push(Vec2::new(1.0, 3.5)).y > 0.0);
        // Far away there is no pressure.
        assert_eq!(crowd.push(Vec2::new(-15.0, -15.0)), Vec2::ZERO);
    }

    #[test]
    fn a_comfortable_crowd_feels_nothing() {
        // Two zombies in a 4 square-unit cell: 0.5 per unit, under 1.0.
        let crowd = crowd(&vec![Vec2::new(1.0, 1.0); 2]);
        assert_eq!(crowd.push(Vec2::new(1.0, 1.0)), Vec2::ZERO);
    }
}
