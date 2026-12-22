#version 460
#extension GL_NV_ray_tracing : require
#extension GL_EXT_debug_printf : enable

layout(set = 0, binding = 0) uniform accelerationStructureNV scene;
layout(location = 0) rayPayloadNV int payload;
layout(location = 0) callableDataNV int callable;

void main() {
    int value = int(gl_LaunchIDNV.x) + 40;
    int product = value * 2;
    debugPrintfEXT("raygen value=%d product=%d", value, product);
    payload = 0;
    traceNV(scene, gl_RayFlagsNoneNV, 0xff, 0, 1, 0, vec3(-1.5, 0.0, 1.0), 0.0, vec3(0.0, 0.0, -1.0), 10.0, 0);
    payload = 0;
    traceNV(scene, gl_RayFlagsNoneNV, 0xff, 0, 1, 0, vec3(1.5, 0.0, 1.0), 0.0, vec3(0.0, 0.0, -1.0), 10.0, 0);
    payload = 0;
    traceNV(scene, gl_RayFlagsNoneNV, 0xff, 0, 1, 0, vec3(0.0, 0.0, 1.0), 0.0, vec3(1.0, 0.0, 0.0), 10.0, 0);
    payload = 0;
    traceNV(scene, gl_RayFlagsNoneNV, 0xff, 0, 1, 1, vec3(0.0, 0.0, 1.0), 0.0, vec3(1.0, 0.0, 0.0), 10.0, 0);
    callable = 0;
    executeCallableNV(0, 0);
}
