cbuffer Params : register(b0) {
    float4 v;
};

cbuffer Control : register(b1) {
    uint flag;
    uint pad0;
    uint pad1;
    uint pad2;
};

cbuffer Extra : register(b2) {
    float4 e;
};

Texture2D<float4> input0 : register(t0);
Texture2D<float4> input1 : register(t1);
RWTexture2D<float4> target0 : register(u0);
RWStructuredBuffer<uint> output : register(u1);

[numthreads(1, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint value = 0;
    if (flag == 0) {
        float4 a = input0.Load(int3(0, 0, 0));
        value = asuint(a.x + v.x);
    } else {
        float4 b = input1.Load(int3(0, 0, 0));
        target0[uint2(0, 0)] = b + e;
        value = asuint(b.y);
    }
    output[tid.x] = value;
}
