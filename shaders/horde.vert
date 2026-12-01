#version 330 core
layout(location = 0) in vec2 a_pos; // XZ; height comes from the terrain

uniform mat4 u_view_proj;
uniform vec3 u_camera;
uniform sampler2D u_heights; // R32F heightfield, one texel per sample
uniform vec2 u_map_size;
uniform vec2 u_grid;         // samples along X and Z
uniform float u_lift;        // raise dots off the ground
uniform float u_radius;      // dot radius in world units
uniform float u_pixels;      // pixels per world unit at distance 1

out vec3 v_world;

void main() {
    // Texel centres sit exactly on the heightfield samples.
    vec2 g = (a_pos / u_map_size + 0.5) * (u_grid - 1.0);
    float h = texture(u_heights, (g + 0.5) / u_grid).r;
    vec3 world = vec3(a_pos.x, h + u_lift, a_pos.y);
    v_world = world;
    gl_Position = u_view_proj * vec4(world, 1.0);
    float d = max(distance(world, u_camera), 0.1);
    gl_PointSize = clamp(2.0 * u_radius * u_pixels / d, 1.5, 16.0);
}
