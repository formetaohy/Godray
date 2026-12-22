#version 450

layout(set = 0, binding = 0) uniform sampler u_sampler;
layout(set = 0, binding = 1) uniform texture2D u_images[2];
layout(set = 0, binding = 2) uniform sampler u_missing_sampler;
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 outColor;

void main() {
    vec4 color = texture(sampler2D(u_images[0], u_sampler), uv);
    if (uv.x < -1.0) {
        color += texture(sampler2D(u_images[1], u_sampler), uv);
        color += texture(sampler2D(u_images[0], u_missing_sampler), uv);
    }
    outColor = color;
}
