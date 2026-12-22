#version 460
#extension GL_EXT_ray_tracing : require
#extension GL_EXT_debug_printf : enable

layout(location = 0) rayPayloadInEXT int payload;
hitAttributeEXT vec2 attrib;

void main() {
    int value = int(attrib.x * 4.0) + 47;
    int product = value * 2;
    debugPrintfEXT("procedural-hit value=%d product=%d", value, product);
    payload = value;
}
