cbuffer Frame : register(b0) {
    row_major float3x2 basis;
    float4x4 world;
    float2 offset;
    int index;
    float4 values[4];
    float4 marker;
};

float4 main(float4 position : SV_Position, nointerpolation int selector : TEXCOORD0) : SV_Target {
    int idx = selector & 3;
    float4 accumulated = mul(position, world);
    accumulated.xy += mul(basis, offset);
    if (idx > 1) {
        accumulated += values[idx];
    } else {
        accumulated += marker * float(idx);
    }
    return accumulated;
}
