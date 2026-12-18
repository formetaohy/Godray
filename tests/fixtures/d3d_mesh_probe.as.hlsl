#ifndef TASK_ENTRY
#define TASK_ENTRY main
#endif

struct MeshPayload {
    uint meshlets;
};

groupshared MeshPayload shared_payload;

[numthreads(32, 1, 1)]
void TASK_ENTRY(uint3 gid : SV_GroupID) {
    shared_payload.meshlets = gid.x + 1;
    DispatchMesh(2, 1, 1, shared_payload);
}
