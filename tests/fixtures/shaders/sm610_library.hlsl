RaytracingAccelerationStructure scene : register(t0);
RWStructuredBuffer<float4> output : register(u0);

struct [raypayload] Payload {
    float4 color : read(caller, closesthit) : write(caller, closesthit);
};

RayDesc makeRay() {
    RayDesc ray;
    ray.Origin = float3(0, 0, 0);
    ray.TMin = 0.01;
    ray.Direction = float3(0, 0, 1);
    ray.TMax = 100.0;
    return ray;
}

[shader("closesthit")]
void closest(inout Payload payload, in BuiltInTriangleIntersectionAttributes attributes) {
    BuiltInTrianglePositions positions = TriangleObjectPositions();
    uint cluster = ClusterID();
    RayQuery<2> query;
    query.TraceRayInline(scene, 0, 0xff, makeRay());
    query.Proceed();
    uint committed = query.CommittedClusterID();
    uint candidateCluster = query.CandidateClusterID();
    BuiltInTrianglePositions candidate = query.CandidateTriangleObjectPositions();
    BuiltInTrianglePositions committedPositions = query.CommittedTriangleObjectPositions();
    payload.color = float4(positions.p0 + positions.p1 + positions.p2, float(cluster + committed + candidateCluster)) + candidate.p0.xyzz + committedPositions.p0.xyzz;
}

[shader("raygeneration")]
void raygeneration() {
    Payload payload;
    payload.color = float4(0, 0, 0, 0);
    TraceRay(scene, 0, 0xff, 0, 1, 0, makeRay(), payload);
    output[0] = payload.color;
}
