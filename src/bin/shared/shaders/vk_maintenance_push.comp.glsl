#version 450
layout(local_size_x = 2) in;

layout(push_constant) uniform PushConstants {
    uint values[2];
} push_data;

layout(std430, set = 0, binding = 0) buffer Output {
    uint values[];
} output_data;

void main() {
    uint index = gl_LocalInvocationID.x;
    output_data.values[index] = push_data.values[index];
}
