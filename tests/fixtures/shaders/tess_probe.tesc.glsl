#version 450

layout(vertices = 4) out;

layout(location = 0) in vec3 control_position[];

layout(location = 0) out vec3 evaluation_position[];

void main() {
    float patch_id = float(gl_PrimitiveID);
    float invocation = float(gl_InvocationID);
    evaluation_position[gl_InvocationID] =
        control_position[gl_InvocationID] + vec3(patch_id * 0.125, invocation * 0.0625, 0.25);
    if (gl_InvocationID == 0) {
        gl_TessLevelOuter[0] = 2.0;
        gl_TessLevelOuter[1] = 2.5;
        gl_TessLevelOuter[2] = 3.0;
        gl_TessLevelOuter[3] = 3.5;
        gl_TessLevelInner[0] = 3.0;
        gl_TessLevelInner[1] = 5.0;
    }
}
