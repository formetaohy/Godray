#version 450
layout(local_size_x = 1) in;
layout(std430, set = 0, binding = 0) buffer Output {
    uint values[];
} output_buffer;
void main() {
    output_buffer.values[gl_GlobalInvocationID.x] = gl_GlobalInvocationID.x + 7u;
}
