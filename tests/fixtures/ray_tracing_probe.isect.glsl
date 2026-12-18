#version 460
#extension GL_EXT_ray_tracing : require
#extension GL_EXT_debug_printf : enable

hitAttributeEXT vec2 attrib;

void main() {
    debugPrintfEXT("intersection primitive=%d", gl_PrimitiveID);
    attrib = vec2(0.25, 0.75);
    reportIntersectionEXT(1.0, 0);
}
