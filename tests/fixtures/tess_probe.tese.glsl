#version 450

layout(quads, fractional_even_spacing, ccw) in;

layout(location = 0) in vec3 evaluation_position[];

layout(location = 0) out vec3 fragment_color;

void main() {
    float u = gl_TessCoord.x;
    float v = gl_TessCoord.y;
    vec3 base = evaluation_position[0] * (1.0 - u) * (1.0 - v)
        + evaluation_position[1] * u * (1.0 - v)
        + evaluation_position[2] * u * v
        + evaluation_position[3] * (1.0 - u) * v;
    gl_Position = vec4(base + vec3(gl_TessCoord.z), 1.0);
    fragment_color = vec3(u * 0.5 + 0.25, v * 0.5 + 0.125, gl_TessCoord.z + 0.0625);
}
