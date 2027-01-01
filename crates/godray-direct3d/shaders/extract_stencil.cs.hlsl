#include "common.hlsli"

#ifdef ARRAY_MS
Texture2DMSArray<uint4> src : register(t0);
#else
Texture2DMS<uint4> src : register(t0);
#endif
RWStructuredBuffer<uint> dst : register(u0);

uint4 load_texel(uint2 coord) {
#ifdef ARRAY_MS
    return src.Load(uint3(coord, p_layer), p_sample);
#else
    return src.Load(coord, p_sample);
#endif
}

[numthreads(64, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint texels = p_width * p_height;
    uint groups = (texels + 3u) / 4u;
    uint group = dispatch_index(tid);
    if (group >= groups) return;
    uint accumulated = 0u;
    for (uint k = 0u; k < 4u; k++) {
        uint t = group * 4u + k;
        if (t < texels) {
            uint2 coord = uint2(t % p_width, t / p_width);
            uint stencil = load_texel(coord).y & 0xFFu;
            accumulated |= stencil << (k * 8u);
        }
    }
    dst[(p_byte_base >> 2u) + group] = accumulated;
}
