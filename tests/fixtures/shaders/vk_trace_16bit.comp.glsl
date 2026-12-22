#version 450
#extension GL_EXT_shader_explicit_arithmetic_types_int16 : require
#extension GL_EXT_shader_explicit_arithmetic_types_float16 : require

layout(local_size_x = 1, local_size_y = 1, local_size_z = 1) in;
layout(set = 0, binding = 0) buffer Output { uint value; } output_buffer;

void main() {
    int16_t a = int16_t(3);
    int16_t b = int16_t(5);
    int16_t product = a * b;
    float16_t scale = float16_t(1.5);
    float16_t scaled = scale * float16_t(2.0);
    output_buffer.value = uint(product) + uint(scaled);
}
