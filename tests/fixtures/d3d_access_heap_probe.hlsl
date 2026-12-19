RWStructuredBuffer<uint> output : register(u0);

[numthreads(1, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID, uint idx : SV_GroupID) {
    RWStructuredBuffer<uint> destination = ResourceDescriptorHeap[idx & 3];
    destination[tid.x] = output[0] + 1;
}
