#include "common.hlsli"

ByteAddressBuffer src : register(t0);

struct PSOut {
    uint coverage : SV_Coverage;
};

PSOut main(float4 position : SV_Position) {
    uint x = min(uint(position.x), p_width - 1u);
    uint y = min(uint(position.y), p_height - 1u);
    uint index = y * p_width + x;
    uint byte_offset = p_byte_base + p_sample * p_stride + index;
    uint word = src.Load(byte_offset & ~3u);
    uint stencil = (word >> ((byte_offset & 3u) * 8u)) & 0xFFu;
    PSOut output;
    output.coverage = ((stencil >> p_mode) & 1u) != 0u ? p_mask : 0u;
    return output;
}
