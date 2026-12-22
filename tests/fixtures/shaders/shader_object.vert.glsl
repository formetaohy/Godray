#version 450
#extension GL_EXT_debug_printf : enable

layout(location = 0) in vec4 inPosition;
layout(location = 0) out vec4 outColor;

void main() {
    int value = int(gl_VertexIndex) + 10;
    int tripled = value * 3;
    debugPrintfEXT("vertex value=%d tripled=%d", value, tripled);
    gl_Position = inPosition;
    outColor = vec4(float(value) * 0.01, 0.4, 0.6, 1.0);
}
