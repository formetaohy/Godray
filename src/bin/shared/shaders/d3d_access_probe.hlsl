struct Params {
    float v;
    uint n;
};

struct Control {
    uint index;
};

ConstantBuffer<Params> params[2] : register(b0, space0);
StructuredBuffer<uint> inputs[3] : register(t0, space0);
RWStructuredBuffer<uint> output : register(u0, space0);
RWTexture2D<float4> targets[2] : register(u1, space0);
ConstantBuffer<Control> control : register(b4, space0);

[numthreads(1, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint index = control.index;
    float v = params[index].v;
    uint input = inputs[index][0];
    output[tid.x] = input + asuint(v);
    RWTexture2D<float4> target = targets[index];
    target[uint2(tid.x, 0)] = float4(float(input), v, 0.0, 1.0);
}
