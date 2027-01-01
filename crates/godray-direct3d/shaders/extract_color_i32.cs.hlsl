#include "common.hlsli"

#ifdef ARRAY_MS
Texture2DMSArray<int4> src : register(t0);
#else
Texture2DMS<int4> src : register(t0);
#endif
RWStructuredBuffer<uint> dst : register(u0);

int4 load_texel(uint2 coord) {
#ifdef ARRAY_MS
    return src.Load(uint3(coord, p_layer), p_sample);
#else
    return src.Load(coord, p_sample);
#endif
}

uint4 pack_color(int4 value) {
    uint4 words = uint4(0u, 0u, 0u, 0u);
    pack_raw_channel(words, p_d0, uint(value.x));
    pack_raw_channel(words, p_d1, uint(value.y));
    pack_raw_channel(words, p_d2, uint(value.z));
    pack_raw_channel(words, p_d3, uint(value.w));
    return words;
}

[numthreads(64, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    uint texels = p_width * p_height;
    if (p_texel_bytes >= 4u) {
        uint index = dispatch_index(tid);
        if (index >= texels) return;
        uint2 coord = uint2(index % p_width, index / p_width);
        store_texel_words(dst, p_byte_base, p_texel_bytes, index, pack_color(load_texel(coord)));
    } else {
        uint texels_per_word = 4u / p_texel_bytes;
        uint groups = (texels + texels_per_word - 1u) / texels_per_word;
        uint group = dispatch_index(tid);
        if (group >= groups) return;
        uint bits = p_texel_bytes * 8u;
        uint accumulated = 0u;
        for (uint k = 0u; k < texels_per_word; k++) {
            uint t = group * texels_per_word + k;
            if (t < texels) {
                uint2 coord = uint2(t % p_width, t / p_width);
                uint4 words = pack_color(load_texel(coord));
                accumulated |= (words.x & mask_bits(bits)) << (k * bits);
            }
        }
        dst[(p_byte_base >> 2u) + group] = accumulated;
    }
}
