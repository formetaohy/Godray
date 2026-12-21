#version 460
#extension GL_EXT_ray_tracing : require
#extension GL_EXT_debug_printf : enable

layout(location = 0) callableDataInEXT int callable;

void main() {
    int value = 46;
    int product = value * 2;
    debugPrintfEXT("callable value=%d product=%d", value, product);
}
