#version 460
#extension GL_EXT_ray_tracing : require
#extension GL_EXT_debug_printf : enable

layout(set = 0, binding = 0) uniform accelerationStructureEXT scene;
layout(location = 0) rayPayloadEXT int payload;
layout(location = 0) callableDataEXT int callable;

void main() {
    int value = int(gl_LaunchIDEXT.x) + 50;
    int product = value * 2;
    debugPrintfEXT("linked-raygen value=%d product=%d", value, product);
    payload = 0;
    traceRayEXT(scene, gl_RayFlagsNoneEXT, 0xff, 0, 1, 0, vec3(-1.5, 0.0, 1.0), 0.0, vec3(0.0, 0.0, -1.0), 10.0, 0);
    payload = 0;
    traceRayEXT(scene, gl_RayFlagsNoneEXT, 0xff, 0, 1, 0, vec3(1.5, 0.0, 1.0), 0.0, vec3(0.0, 0.0, -1.0), 10.0, 0);
    payload = 0;
    traceRayEXT(scene, gl_RayFlagsNoneEXT, 0xff, 0, 1, 0, vec3(0.0, 4.0, 1.0), 0.0, vec3(0.0, 0.0, -1.0), 10.0, 0);
    payload = 0;
    traceRayEXT(scene, gl_RayFlagsNoneEXT, 0xff, 0, 1, 0, vec3(3.0, 4.0, 1.0), 0.0, vec3(0.0, 0.0, -1.0), 10.0, 0);
    payload = 0;
    traceRayEXT(scene, gl_RayFlagsNoneEXT, 0xff, 0, 1, 0, vec3(0.0, 0.0, 1.0), 0.0, vec3(1.0, 0.0, 0.0), 10.0, 0);
    payload = 0;
    traceRayEXT(scene, gl_RayFlagsNoneEXT, 0xff, 0, 1, 1, vec3(0.0, 0.0, 1.0), 0.0, vec3(1.0, 0.0, 0.0), 10.0, 0);
    callable = 0;
    executeCallableEXT(0, 0);
}
