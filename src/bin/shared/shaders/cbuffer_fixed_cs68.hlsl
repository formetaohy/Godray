struct Params {
    float4 v;
    uint n;
};

ConstantBuffer<Params> params[2] : register(b0);

RWStructuredBuffer<uint> output : register(u0);

[numthreads(1, 1, 1)]
void main() {
    output[0] = asuint(params[0].v.x) + params[1].n;
}
