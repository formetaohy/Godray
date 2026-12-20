#version 450
#extension GL_KHR_shader_subgroup_arithmetic : enable
layout(local_size_x = 32, local_size_y = 1, local_size_z = 1) in;
layout(set = 0, binding = 0, std430) buffer Out {
    uint data[];
} outbuf;
shared uint shared_data[32];
void main() {
    uint index = gl_LocalInvocationIndex;
    shared_data[index] = index + 1u;
    barrier();
    uint value = shared_data[(index + 1u) & 31u];
    uint total = subgroupAdd(value);
    uint lane = gl_SubgroupInvocationID;
    barrier();
    if (index == 0u) {
        outbuf.data[gl_WorkGroupID.x] = total + lane;
    }
}
