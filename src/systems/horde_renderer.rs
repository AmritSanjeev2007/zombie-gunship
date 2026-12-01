use anyhow::anyhow;
use glam::Vec3;
use glow::HasContext;

use crate::engine::{FrameContext, System};
use crate::map::Heightfield;
use crate::render::{ShaderProgram, fog};

const VERTEX_PATH: &str = "./shaders/horde.vert";
const FRAGMENT_PATH: &str = "./shaders/horde.frag";

/// GL objects for drawing the horde.
struct Gpu {
    shader: ShaderProgram,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    heights: Option<(u64, glow::Texture)>,
}

/// Draws every zombie in [`Resources::horde`](crate::engine::Resources::horde)
/// as a green dot. Positions are streamed to the GPU each frame; heights come
/// from the heightfield, uploaded as a texture whenever the map changes.
pub struct HordeRendererSystem {
    gpu: Option<Gpu>,
    failed: bool,
    pub color: Vec3,
    /// Dot radius in world units.
    pub radius: f32,
    /// Raise dots this far above the terrain.
    pub lift: f32,
}

impl Default for HordeRendererSystem {
    fn default() -> Self {
        Self {
            gpu: None,
            failed: false,
            color: Vec3::new(0.35, 0.95, 0.25),
            radius: 0.3,
            lift: 0.3,
        }
    }
}

fn create(gl: &glow::Context) -> anyhow::Result<Gpu> {
    let vertex = std::fs::read_to_string(VERTEX_PATH)?;
    let fragment = std::fs::read_to_string(FRAGMENT_PATH)?;
    let shader = ShaderProgram::new(gl, &vertex, &fragment)?;
    unsafe {
        let vao = gl.create_vertex_array().map_err(|e| anyhow!(e))?;
        let vbo = gl.create_buffer().map_err(|e| anyhow!(e))?;
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        Ok(Gpu {
            shader,
            vao,
            vbo,
            heights: None,
        })
    }
}

fn upload_heights(gl: &glow::Context, field: &Heightfield) -> anyhow::Result<glow::Texture> {
    let bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(
            field.data.as_ptr().cast(),
            std::mem::size_of_val(&field.data[..]),
        )
    };
    unsafe {
        let texture = gl.create_texture().map_err(|e| anyhow!(e))?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::R32F as i32,
            field.cols as i32,
            field.rows as i32,
            0,
            glow::RED,
            glow::FLOAT,
            glow::PixelUnpackData::Slice(Some(bytes)),
        );
        for (param, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, param, value as i32);
        }
        gl.bind_texture(glow::TEXTURE_2D, None);
        Ok(texture)
    }
}

impl System for HordeRendererSystem {
    fn name(&self) -> &'static str {
        "Horde renderer"
    }

    fn render(&mut self, ctx: &mut FrameContext) {
        let gl = ctx.gl;
        let (Some(camera), Some(map), Some(sim)) = (
            ctx.resources.camera,
            ctx.resources.map.as_ref(),
            ctx.resources.horde.as_ref(),
        ) else {
            return;
        };
        if self.failed {
            return;
        }
        if self.gpu.is_none() {
            match create(gl) {
                Ok(gpu) => self.gpu = Some(gpu),
                Err(err) => {
                    eprintln!("horde renderer: {err:#}");
                    self.failed = true;
                    return;
                }
            }
        }
        let gpu = self.gpu.as_mut().unwrap();

        let revision = ctx.resources.map_revision;
        if gpu.heights.is_none_or(|(r, _)| r != revision) {
            if let Some((_, old)) = gpu.heights.take() {
                unsafe { gl.delete_texture(old) };
            }
            match upload_heights(gl, &map.heights) {
                Ok(t) => gpu.heights = Some((revision, t)),
                Err(err) => {
                    eprintln!("horde renderer: {err:#}");
                    return;
                }
            }
        }
        let count = sim.horde.len();
        if count == 0 {
            return;
        }

        let positions = &sim.horde.pos;
        let bytes: &[u8] = unsafe {
            std::slice::from_raw_parts(
                positions.as_ptr().cast(),
                std::mem::size_of_val(&positions[..]),
            )
        };
        let shader = &gpu.shader;
        unsafe {
            // Orphan the old storage so the driver needn't wait for last
            // frame's draw before we overwrite it.
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(gpu.vbo));
            gl.buffer_data_size(glow::ARRAY_BUFFER, bytes.len() as i32, glow::STREAM_DRAW);
            gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, bytes);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.enable(glow::PROGRAM_POINT_SIZE);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, gpu.heights.map(|(_, t)| t));
        }

        shader.bind(gl);
        shader.set_mat4(gl, "u_view_proj", &camera.view_projection());
        shader.set_vec3(gl, "u_camera", camera.position);
        shader.set_i32(gl, "u_heights", 0);
        shader.set_vec2(gl, "u_map_size", map.heights.size);
        shader.set_vec2(
            gl,
            "u_grid",
            glam::Vec2::new(map.heights.cols as f32, map.heights.rows as f32),
        );
        shader.set_f32(gl, "u_lift", self.lift);
        shader.set_f32(gl, "u_radius", self.radius);
        // projection[1][1] is 1 / tan(fov / 2).
        let pixels = 0.5 * ctx.resources.viewport.height as f32 * camera.projection.y_axis.y;
        shader.set_f32(gl, "u_pixels", pixels);
        shader.set_vec3(gl, "u_color", self.color);
        fog::set_uniforms(gl, shader, &ctx.resources.fog, Some(map));

        unsafe {
            gl.bind_vertex_array(Some(gpu.vao));
            gl.draw_arrays(glow::POINTS, 0, count as i32);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.disable(glow::PROGRAM_POINT_SIZE);
        }
    }

    fn destroy(&mut self, gl: &glow::Context) {
        if let Some(gpu) = self.gpu.take() {
            gpu.shader.destroy(gl);
            unsafe {
                gl.delete_vertex_array(gpu.vao);
                gl.delete_buffer(gpu.vbo);
                if let Some((_, t)) = gpu.heights {
                    gl.delete_texture(t);
                }
            }
        }
    }
}
