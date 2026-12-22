#version 450
#extension GL_EXT_buffer_reference : require
#extension GL_ARB_gpu_shader_int64 : require
layout(local_size_x = 1, local_size_y = 1, local_size_z = 1) in;

layout(set = 0, binding = 0) buffer Storage { uint value; } buffers[3];
layout(set = 0, binding = 1) uniform Params { uint factor; } params[2];
layout(set = 0, binding = 2, rgba8) uniform writeonly image2D images[2];

layout(buffer_reference, std430, buffer_reference_align = 4) readonly buffer ReadRef {
    uint value;
};
layout(buffer_reference, std430, buffer_reference_align = 4) buffer WriteRef {
    uint value;
};

layout(push_constant) uniform Push {
    uint index;
    uint pad;
    uint64_t read_address;
    uint64_t write_address;
} pc;

void main() {
    uint value = buffers[pc.index].value * params[pc.index].factor;
    buffers[2].value = value + 1;
    uint bda = ReadRef(pc.read_address).value;
    WriteRef(pc.write_address).value = bda + value;
    imageStore(images[pc.index], ivec2(0, 0), vec4(float(value), float(pc.index), 0.0, 1.0));
}
