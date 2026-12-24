#include "common.hlsli"

ByteAddressBuffer src : register(t0);

struct PSOut {
    float4 color : SV_Target0;
    uint coverage : SV_Coverage;
};

PSOut main(float4 position : SV_Position) {
    uint x = min(uint(position.x), p_width - 1u);
    uint y = min(uint(position.y), p_height - 1u);
    uint index = y * p_width + x;
    uint byte_offset = p_byte_base + p_sample * p_stride + index * p_texel_bytes;
    uint4 words = load_canonical(src, byte_offset, p_texel_bytes);
    PSOut output;
    output.color = float4(
        decode_float_channel(words, p_d0, 0.0),
        decode_float_channel(words, p_d1, 0.0),
        decode_float_channel(words, p_d2, 0.0),
        decode_float_channel(words, p_d3, 1.0));
    output.coverage = p_mask;
    return output;
}
