#ifndef MESH_ENTRY
#define MESH_ENTRY main
#endif

struct VertexOut {
    float4 position : SV_Position;
    float4 color : COLOR0;
};

struct PrimOut {
    float4 data : COLOR1;
};

struct MeshPayload {
    uint meshlets;
};

[outputtopology("triangle")]
[numthreads(3, 1, 1)]
void MESH_ENTRY(
    uint gtid : SV_GroupIndex,
    uint3 gid : SV_GroupID,
#ifdef WITH_PAYLOAD
    in payload MeshPayload mesh_payload,
#endif
    out indices uint3 indices[1],
    out vertices VertexOut vertices[3],
    out primitives PrimOut primitives[1]
) {
    SetMeshOutputCounts(3, 1);
    uint meshlet = gid.x;
#ifdef WITH_PAYLOAD
    float payload_tint = float(mesh_payload.meshlets) * 0.001;
#else
    float payload_tint = 0.0;
#endif
    uint vertex = gtid;
#ifdef HISTORY_PROBE
    float2 corner2 = vertex == 0 ? float2(-1.0, -1.0) : (vertex == 1 ? float2(3.0, -1.0) : float2(-1.0, 3.0));
    vertices[vertex].position = float4(corner2, 0.75, 1.0);
    vertices[vertex].color = float4(1.0, 0.25, 0.5, 1.0);
#else
    float3 base = float3(float(meshlet) * 0.25, float(meshlet) * -0.5, float(meshlet) * 1.5 + 0.125);
    float3 corner = float3(float(vertex) * 0.5 + 0.0625, float(vertex) * -0.25 + 0.03125, float(vertex) + 1.0);
    vertices[vertex].position = float4(base + corner, 1.0);
    vertices[vertex].color = float4(
        float(meshlet * 3 + vertex) * 0.125 + 0.5,
        float(vertex) * 0.3 + 0.1,
        float(meshlet) * 0.7 + 0.05,
        1.0);
#endif
    indices[0] = uint3(0, 1, 2);
    if (vertex == 0) {
        primitives[0].data = float4(float(meshlet) * 0.5 + 0.25, payload_tint, 0.0, 1.0);
    }
}
