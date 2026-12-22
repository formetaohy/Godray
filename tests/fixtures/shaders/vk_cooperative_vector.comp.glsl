#version 450
#extension GL_NV_cooperative_vector : require
#extension GL_EXT_shader_explicit_arithmetic_types_int32 : require
layout(local_size_x = 1, local_size_y = 1, local_size_z = 1) in;
layout(set = 0, binding = 0) buffer Output { uint value[]; } output_buffer;
void main() {
    coopvecNV<uint32_t, 4> vec = coopvecNV<uint32_t, 4>(3u, 4u, 5u, 6u);
    coopVecStoreNV(vec, output_buffer.value, 0u);
}
