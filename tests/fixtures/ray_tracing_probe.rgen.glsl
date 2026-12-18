#version 460
#extension GL_EXT_ray_tracing : require
#extension GL_EXT_debug_printf : enable

void main() {
    int value = int(gl_LaunchIDEXT.x) + 40;
    int product = value * 2;
    debugPrintfEXT("raygen value=%d product=%d", value, product);
}
