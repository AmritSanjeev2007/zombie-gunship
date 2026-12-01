//! A small Wavefront OBJ loader: positions, normals and triangles/polygons,
//! split into one part per material so each can be drawn in its own colour.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context as _, Result, anyhow};
use glam::Vec3;

use super::mesh::Vertex;

/// The triangles that share one material.
#[derive(Clone, Debug, Default)]
pub struct ObjPart {
    /// `Kd` from the material library, or white if it has none.
    pub color: Vec3,
    pub vertices: Vec<Vertex>,
}

/// Loads `path` and its `mtllib`. Faces without normals get flat ones.
pub fn load(path: &Path) -> Result<Vec<ObjPart>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut colors: HashMap<String, Vec3> = HashMap::new();
    let mut positions: Vec<Vec3> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    let mut parts: Vec<(String, ObjPart)> = Vec::new();
    let mut current = String::new();

    for (line_no, line) in text.lines().enumerate() {
        let mut t = line.split_whitespace();
        let err = || anyhow!("{}:{}: bad line {line:?}", path.display(), line_no + 1);
        let vec3 = |t: &mut std::str::SplitWhitespace| -> Result<Vec3> {
            let mut c = [0.0; 3];
            for v in &mut c {
                *v = t.next().ok_or_else(err)?.parse().map_err(|_| err())?;
            }
            Ok(Vec3::from_array(c))
        };
        match t.next() {
            Some("v") => positions.push(vec3(&mut t)?),
            Some("vn") => normals.push(vec3(&mut t)?),
            Some("mtllib") => {
                if let Some(name) = t.next() {
                    colors.extend(load_mtl(&dir.join(name))?);
                }
            }
            Some("usemtl") => current = t.next().unwrap_or_default().to_string(),
            Some("f") => {
                let mut corners = Vec::new();
                for c in t {
                    let mut it = c.split('/');
                    let index = |s: Option<&str>, len: usize| -> Option<usize> {
                        let i: i64 = s.filter(|s| !s.is_empty())?.parse().ok()?;
                        let i = if i < 0 { len as i64 + i } else { i - 1 };
                        (0..len as i64).contains(&i).then_some(i as usize)
                    };
                    let v = index(it.next(), positions.len()).ok_or_else(err)?;
                    let _uv = it.next();
                    let n = index(it.next(), normals.len());
                    corners.push((positions[v], n.map(|n| normals[n])));
                }
                if corners.len() < 3 {
                    return Err(err());
                }
                let flat = (corners[1].0 - corners[0].0)
                    .cross(corners[2].0 - corners[0].0)
                    .normalize_or_zero();
                let part = match parts.iter_mut().find(|(m, _)| *m == current) {
                    Some((_, p)) => p,
                    None => {
                        let color = colors.get(&current).copied().unwrap_or(Vec3::ONE);
                        parts.push((
                            current.clone(),
                            ObjPart {
                                color,
                                vertices: Vec::new(),
                            },
                        ));
                        &mut parts.last_mut().unwrap().1
                    }
                };
                for k in 1..corners.len() - 1 {
                    for (p, n) in [corners[0], corners[k], corners[k + 1]] {
                        part.vertices.push(Vertex {
                            position: p.to_array(),
                            normal: n.unwrap_or(flat).to_array(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(parts.into_iter().map(|(_, p)| p).collect())
}

/// Diffuse colours (`Kd`) by material name.
fn load_mtl(path: &Path) -> Result<HashMap<String, Vec3>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut out = HashMap::new();
    let mut name = String::new();
    for line in text.lines() {
        let mut t = line.split_whitespace();
        match t.next() {
            Some("newmtl") => name = t.next().unwrap_or_default().to_string(),
            Some("Kd") => {
                let c: Vec<f32> = t.filter_map(|v| v.parse().ok()).collect();
                if c.len() == 3 {
                    out.insert(name.clone(), Vec3::new(c[0], c[1], c[2]));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_the_boss_meshes() {
        for kind in crate::zombies::bosses::BossKind::ALL {
            let path = Path::new(kind.base_stats().mesh);
            let parts = load(path).unwrap();
            assert!(parts.len() >= 4, "{path:?}");
            let tris: usize = parts.iter().map(|p| p.vertices.len() / 3).sum();
            assert!(tris > 200, "{path:?}: {tris}");
            // Materials came through, not the white fallback.
            assert!(parts.iter().all(|p| p.color != Vec3::ONE));
            let min_y = parts
                .iter()
                .flat_map(|p| &p.vertices)
                .map(|v| v.position[1])
                .fold(f32::MAX, f32::min);
            assert!(min_y.abs() < 0.05, "feet should be at y = 0, got {min_y}");
        }
    }
}
