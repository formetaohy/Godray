#version 450
#extension GL_EXT_debug_printf : enable

layout(location = 0) in vec4 inColor;
layout(location = 0) out vec4 outColor;

void main() {
    int value = int(gl_FragCoord.x) + 7;
    int doubled = value * 2;
    debugPrintfEXT("fragment value=%d doubled=%d", value, doubled);
    outColor = vec4(inColor.rgb, 1.0);
}
