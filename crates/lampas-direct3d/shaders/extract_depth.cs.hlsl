#include "common.hlsli"

#ifdef ARRAY_MS
Texture2DMSArray<float4> src : register(t0);
#else
Texture2DMS<float4> src : register(t0);
#endif
RWStructuredBuffer<uint> dst : register(u0);

float4 load_texel(uint2 coord) {
#ifdef ARRAY_MS
    return src.Load(uint3(coord, p_layer), p_sample);
#else
    return src.Load(coord, p_sample);
#endif
}

[numthreads(64, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint texels = p_width * p_height;
    if (p_mode == 1u) {
        uint groups = (texels + 1u) / 2u;
        uint group = tid.x;
        if (group >= groups) return;
        uint accumulated = 0u;
        for (uint k = 0u; k < 2u; k++) {
            uint t = group * 2u + k;
            if (t < texels) {
                uint2 coord = uint2(t % p_width, t / p_width);
                float depth = load_texel(coord).x;
                uint raw = uint(round(clamp(depth, 0.0, 1.0) * 65535.0));
                accumulated |= (raw & 0xFFFFu) << (k * 16u);
            }
        }
        dst[(p_byte_base >> 2u) + group] = accumulated;
    } else {
        uint index = tid.x;
        if (index >= texels) return;
        uint2 coord = uint2(index % p_width, index / p_width);
        float depth = load_texel(coord).x;
        uint raw = (p_mode == 0u)
            ? (uint(round(clamp(depth, 0.0, 1.0) * 16777215.0)) & 0xFFFFFFu)
            : asuint(depth);
        dst[(p_byte_base >> 2u) + index] = raw;
    }
}
