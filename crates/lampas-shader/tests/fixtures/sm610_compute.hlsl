RWStructuredBuffer<uint> values : register(u0);

groupshared uint tile[16384];

[numthreads(64, 1, 1)]
[GroupSharedLimit(65536)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint index = tid.x;
    tile[index] = index;
    GroupMemoryBarrierWithGroupSync();
    values[index] = tile[index] + GetGroupWaveIndex() + GetGroupWaveCount();
}
