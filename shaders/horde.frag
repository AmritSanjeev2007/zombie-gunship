#version 330 core
in vec3 v_world;
out vec4 frag_color;

uniform vec3 u_color;

// --- Fog (same block in terrain.frag and mesh.frag; see render/fog.rs) ---
uniform vec3 u_fog_color;
uniform vec3 u_fog_range;   // start, end (beyond the map edge), outside dim
uniform vec3 u_fog_ground;  // mist density, plain height, mist thickness
uniform vec3 u_map_half;    // xy: half extents of the map

float outside_distance(vec3 world) {
    return length(max(abs(world.xz) - u_map_half.xy, 0.0));
}

vec3 apply_fog(vec3 color, vec3 world) {
    float d = outside_distance(world);
    float blanket = smoothstep(u_fog_range.x, u_fog_range.y, d);
    float low = 1.0 - smoothstep(u_fog_ground.y, u_fog_ground.y + u_fog_ground.z, world.y);
    float mist = clamp(u_fog_ground.x * low * smoothstep(0.0, 25.0, d), 0.0, 1.0);
    float f = 1.0 - (1.0 - blanket) * (1.0 - mist);
    return mix(color, u_fog_color, f);
}

void main() {
    // Round dots, slightly darker at the rim so crowds keep some texture.
    vec2 c = gl_PointCoord * 2.0 - 1.0;
    float r2 = dot(c, c);
    if (r2 > 1.0) discard;
    vec3 color = u_color * (1.0 - 0.35 * r2);
    frag_color = vec4(apply_fog(color, v_world), 1.0);
}
