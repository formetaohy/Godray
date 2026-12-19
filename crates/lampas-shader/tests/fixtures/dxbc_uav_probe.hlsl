RWStructuredBuffer<uint> output : register(u0);
RWStructuredBuffer<uint> input : register(u1);

[numthreads(1, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    output[tid.x] = input[tid.x] + 1u;
}
