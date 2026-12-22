#version 450

layout(location = 0) out vec4 outColor;

void main() {
    uint instance = gl_InstanceIndex;
    vec4 color;
    float z;
    bool reversed = false;
    if (instance == 0u) {
        color = vec4(0.2, 0.3, 0.9, 1.0);
        z = 0.25;
    } else if (instance == 1u) {
        color = vec4(0.2, 0.9, 0.3, 1.0);
        z = 0.75;
    } else if (instance == 2u) {
        color = vec4(0.2, 0.9, 0.3, 1.0);
        z = 0.3;
    } else if (instance == 3u) {
        color = vec4(0.9, 0.2, 0.2, 1.0);
        z = 0.4;
        reversed = true;
    } else if (instance == 4u) {
        color = vec4(0.5, 0.25, 0.75, 0.5);
        z = 0.5;
    } else {
        color = vec4(0.8, 0.6, 0.4, 1.0);
        z = 0.5;
    }
    uint vertex = reversed ? 2u - uint(gl_VertexIndex) : uint(gl_VertexIndex);
    vec2 positions[3] = vec2[3](vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    gl_Position = vec4(positions[vertex], z, 1.0);
    outColor = color;
}
