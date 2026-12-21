#version 450

layout(location = 0) out vec3 control_position;

void main() {
    float index = float(gl_VertexIndex);
    control_position = vec3(index * 0.25 + 0.0625, index * -0.5 + 0.03125, index * 0.125 + 0.5);
    gl_Position = vec4(control_position, 1.0);
}
