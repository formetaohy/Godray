#version 460
#extension GL_EXT_ray_tracing : require
#extension GL_EXT_debug_printf : enable

layout(location = 0) rayPayloadInEXT int payload;

void main() {
    int value = 43;
    int product = value * 2;
    debugPrintfEXT("any-hit value=%d product=%d", value, product);
}
