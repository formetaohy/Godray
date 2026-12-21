#version 460
#extension GL_EXT_ray_tracing : require
#extension GL_EXT_debug_printf : enable

layout(location = 0) rayPayloadInEXT int payload;

void main() {
    int value = 44;
    int product = value * 2;
    debugPrintfEXT("miss-a value=%d product=%d", value, product);
    payload = value;
}
