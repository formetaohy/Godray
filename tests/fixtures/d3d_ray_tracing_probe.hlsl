#include "../../crates/lampas-shader/tests/fixtures/lampas_message.hlsl"

struct Payload {
    int value;
    int pad;
};

RaytracingAccelerationStructure scene : register(t0);
RWStructuredBuffer<uint> outbuf : register(u0);

[shader("raygeneration")]
void RayGen() {
    int value = int(DispatchRaysIndex().x) + 40;
    int product = value * 2;
    LampasMessage("raygen value=%d product=%d", value, product);
#ifdef PROBE_OVERRIDE
    outbuf[0] = 1000;
#else
    outbuf[0] = value;
#endif
    outbuf[1] = product;
    Payload payload = {0, 0};
    RayDesc ray;
    ray.Origin = float3(-1.5, 0.0, 1.0);
    ray.Direction = float3(0.0, 0.0, -1.0);
    ray.TMin = 0.0;
    ray.TMax = 10.0;
    TraceRay(scene, RAY_FLAG_NONE, 0xff, 0, 1, 0, ray, payload);
    outbuf[2] = payload.value;
    payload.value = 0;
    ray.Origin = float3(1.5, 0.0, 1.0);
    TraceRay(scene, RAY_FLAG_NONE, 0xff, 0, 1, 0, ray, payload);
    outbuf[3] = payload.value;
    payload.value = 0;
    ray.Origin = float3(0.0, 0.0, 1.0);
    ray.Direction = float3(1.0, 0.0, 0.0);
    TraceRay(scene, RAY_FLAG_NONE, 0xff, 0, 1, 0, ray, payload);
    outbuf[4] = payload.value;
    payload.value = 0;
    TraceRay(scene, RAY_FLAG_NONE, 0xff, 0, 1, 1, ray, payload);
    outbuf[5] = payload.value;
    payload.value = 0;
    CallShader(0, payload);
    outbuf[6] = payload.value;
    outbuf[16] = 16;
}

[shader("miss")]
void MissA(inout Payload payload : SV_RayPayload) {
    int value = payload.pad + 44;
    int product = value * 2;
    LampasMessage("miss a %d", value);
    payload.value = product / 2;
    outbuf[17] = 17;
}

[shader("miss")]
void MissB(inout Payload payload : SV_RayPayload) {
    int value = payload.pad + 45;
    int product = value * 2;
    LampasMessage("miss b %d", value);
    payload.value = product / 2;
    outbuf[18] = 18;
}

[shader("callable")]
void Callable(inout Payload payload : SV_CallableData) {
    int value = payload.pad + 46;
    int product = value * 2;
    LampasMessage("callable %d", value);
    payload.value = product / 2;
    outbuf[19] = 19;
}

[shader("closesthit")]
void ClosestHit(
    inout Payload payload : SV_RayPayload,
    BuiltInTriangleIntersectionAttributes attributes : SV_IntersectionAttributes
) {
    int value = 42;
    int product = value * 2;
    LampasMessage("closest hit %d", product / 2);
    payload.value += product / 2;
    outbuf[20] = 20;
}

[shader("closesthit")]
void ClosestHitAlt(
    inout Payload payload : SV_RayPayload,
    BuiltInTriangleIntersectionAttributes attributes : SV_IntersectionAttributes
) {
    int value = 47;
    int product = value * 2;
    LampasMessage("closest hit alt %d", product / 2);
    payload.value += product / 2;
    outbuf[21] = 21;
}

[shader("anyhit")]
void AnyHit(
    inout Payload payload : SV_RayPayload,
    BuiltInTriangleIntersectionAttributes attributes : SV_IntersectionAttributes
) {
    int value = 43;
    int product = value * 2;
    LampasMessage("any hit %d", product / 2);
    payload.value += product / 2;
    outbuf[22] = 22;
}
