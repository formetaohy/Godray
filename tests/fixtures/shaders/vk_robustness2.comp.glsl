#version 450
layout(local_size_x = 1, local_size_y = 1, local_size_z = 1) in;
layout(set = 0, binding = 0) buffer Output { uint value; } output_buffer;
layout(set = 0, binding = 1) readonly buffer Input { uint value; } null_input;
void main() {
    output_buffer.value = null_input.value + 1u;
}
