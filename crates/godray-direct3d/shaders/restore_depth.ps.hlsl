#include "common.hlsli"

ByteAddressBuffer src : register(t0);

struct PSOut {
    float depth : SV_Depth;
    uint coverage : SV_Coverage;
};

PSOut main(float4 position : SV_Position) {
    uint x = min(uint(position.x), p_width - 1u);
    uint y = min(uint(position.y), p_height - 1u);
    uint index = y * p_width + x;
    uint byte_offset = p_byte_base + p_sample * p_stride + index * p_texel_bytes;
    float depth;
    if (p_mode == 1u) {
        uint word = src.Load(byte_offset & ~3u);
        uint raw = (word >> ((byte_offset & 3u) * 8u)) & 0xFFFFu;
        depth = unorm_to_float(raw, 16u);
    } else if (p_mode == 0u) {
        uint raw = src.Load(byte_offset) & 0xFFFFFFu;
        depth = unorm_to_float(raw, 24u);
    } else {
        depth = asfloat(src.Load(byte_offset));
    }
    PSOut output;
    output.depth = depth;
    output.coverage = p_mask;
    return output;
}
