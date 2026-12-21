#version 450
#extension GL_ARB_gpu_shader_int64 : require
#extension GL_EXT_shader_realtime_clock : require
layout(local_size_x = 1, local_size_y = 1, local_size_z = 1) in;
layout(set = 0, binding = 0) buffer Output { uint value; } output_buffer;
void main() {
    uint64_t now = clockRealtimeEXT();
    output_buffer.value = (now == uint64_t(0)) ? 2u : 1u;
}
