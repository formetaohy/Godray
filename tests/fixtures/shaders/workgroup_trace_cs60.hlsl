RWStructuredBuffer<uint> outbuf : register(u0);
groupshared uint shared_data[32];
[numthreads(32, 1, 1)]
void main(uint3 gid : SV_GroupID, uint idx : SV_GroupIndex, uint tid : SV_GroupThreadID)
{
    shared_data[idx] = idx + 1u;
    GroupMemoryBarrierWithGroupSync();
    uint value = shared_data[(idx + 1u) & 31u];
    uint total = WaveActiveSum(value);
    uint lane = WaveGetLaneIndex();
    GroupMemoryBarrierWithGroupSync();
    if (idx == 0u) outbuf[gid.x] = total + lane;
}
