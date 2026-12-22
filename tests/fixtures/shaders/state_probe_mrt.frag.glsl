#version 450

layout(location = 0) in vec4 inColor;
layout(location = 0) out vec4 outColor0;
layout(location = 1) out vec4 outColor1;

void main() {
    outColor0 = inColor;
    outColor1 = inColor;
}
