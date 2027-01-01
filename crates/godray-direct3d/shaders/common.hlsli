cbuffer Params : register(b0) {
    uint p_width;
    uint p_height;
    uint p_sample;
    uint p_layer;
    uint p_byte_base;
    uint p_stride;
    uint p_mask;
    uint p_texel_bytes;
    uint p_d0;
    uint p_d1;
    uint p_d2;
    uint p_d3;
    uint p_mode;
    uint p_pad0;
    uint p_pad1;
    uint p_pad2;
};

uint mask_bits(uint bits) {
    return bits >= 32u ? 0xFFFFFFFFu : ((1u << bits) - 1u);
}

void unpack_desc(uint desc, out uint kind, out uint bits, out uint offset) {
    offset = desc & 0xFFu;
    bits = (desc >> 8u) & 0xFFu;
    kind = (desc >> 16u) & 0xFFu;
}

void put_bits(inout uint4 words, uint offset, uint bits, uint value) {
    value &= mask_bits(bits);
    uint index = offset >> 5u;
    uint shift = offset & 31u;
    uint low = value << shift;
    bool crosses = shift + bits > 32u;
    uint high = crosses ? (value >> (32u - shift)) : 0u;
    if (index == 0u) {
        words.x |= low;
        if (crosses) words.y |= high;
    } else if (index == 1u) {
        words.y |= low;
        if (crosses) words.z |= high;
    } else if (index == 2u) {
        words.z |= low;
        if (crosses) words.w |= high;
    } else {
        words.w |= low;
    }
}

uint word_at(uint4 words, uint index) {
    if (index == 0u) return words.x;
    if (index == 1u) return words.y;
    if (index == 2u) return words.z;
    return words.w;
}

uint extract_bits(uint4 words, uint offset, uint bits) {
    uint index = offset >> 5u;
    uint shift = offset & 31u;
    uint low = word_at(words, index) >> shift;
    if (shift + bits > 32u) {
        low |= word_at(words, index + 1u) << (32u - shift);
    }
    return low & mask_bits(bits);
}

float unorm_to_float(uint raw, uint bits) {
    uint mask = (1u << bits) - 1u;
    if (raw == 0u) return 0.0;
    if (raw >= mask) return 1.0;
    uint k = firstbithigh(raw);
    uint s0 = raw << (23u - k);
    uint q = (2u * s0 + mask) / (2u * mask);
    uint sig = s0 + q;
    uint exponent = k + 127u - bits;
    return asfloat((exponent << 23u) | (sig & 0x7FFFFFu));
}

float decode_ufloat(uint raw, uint bits) {
    uint mantissa_bits = bits - 5u;
    uint exponent = raw >> mantissa_bits;
    uint mantissa = raw & mask_bits(mantissa_bits);
    float fraction = float(mantissa) / float(1u << mantissa_bits);
    if (exponent == 0u) return fraction * exp2(-14.0);
    if (exponent == 31u) return asfloat(mantissa == 0u ? 0x7F800000u : 0x7FC00000u);
    return (1.0 + fraction) * exp2(float(exponent) - 15.0);
}

uint encode_ufloat(float value, uint bits) {
    uint mantissa_bits = bits - 5u;
    uint exponent_mask = 31u << mantissa_bits;
    if (value != value) return exponent_mask | 1u;
    if (!(value > 0.0)) return 0u;
    uint float_bits = asuint(value);
    uint float_exponent = (float_bits >> 23u) & 0xFFu;
    uint float_mantissa = float_bits & 0x7FFFFFu;
    if (float_exponent == 0xFFu) return exponent_mask;
    int exponent = int(float_exponent) - 127;
    int target = exponent + 15;
    if (target <= 0) {
        uint mantissa = uint(value * exp2(float(14u + mantissa_bits)) + 0.5);
        if (mantissa >= (1u << mantissa_bits)) return 1u << mantissa_bits;
        return mantissa;
    }
    if (target >= 31) return exponent_mask;
    uint shift = 23u - mantissa_bits;
    uint rounding = 1u << (shift - 1u);
    uint mantissa = (float_mantissa + rounding) >> shift;
    if (mantissa >= (1u << mantissa_bits)) {
        mantissa = 0u;
        target += 1;
        if (target >= 31) return exponent_mask;
    }
    return (uint(target) << mantissa_bits) | mantissa;
}

uint unorm_float_to_raw(float value, uint bits) {
    value = clamp(value, 0.0, 1.0);
    uint mask = mask_bits(bits);
    if (value <= 0.0) return 0u;
    if (value >= 1.0) return mask;
    uint word = asuint(value) & 0x7FFFFFFFu;
    uint exponent = (word >> 23u) & 0xFFu;
    int k = int(exponent) - 127 + int(bits);
    uint significand = (1u << 23u) | (word & 0x7FFFFFu);
    uint shift = 23u - uint(k);
    uint candidate = significand >> shift;
    if (candidate <= mask && asuint(unorm_to_float(candidate, bits)) == word) {
        return candidate;
    }
    if (candidate > 0u && candidate - 1u <= mask
        && asuint(unorm_to_float(candidate - 1u, bits)) == word) {
        return candidate - 1u;
    }
    return candidate & mask;
}

uint encode_float_value(float value, uint kind, uint bits) {
    uint result = 0u;
    if (kind == 1u) {
        result = unorm_float_to_raw(value, bits);
    } else if (kind == 2u) {
        float scale = float((1u << (bits - 1u)) - 1u);
        float clamped = clamp(value, -1.0, 1.0);
        int raw = round(clamped * scale);
        result = uint(raw) & mask_bits(bits);
    } else if (kind == 3u) {
        result = (bits == 16u) ? (f32tof16(value) & 0xFFFFu) : asuint(value);
    } else if (kind == 4u) {
        result = encode_ufloat(value, bits);
    }
    return result;
}

float decode_float_value(uint raw, uint kind, uint bits) {
    float result = 0.0;
    if (kind == 1u) {
        result = unorm_to_float(raw & mask_bits(bits), bits);
    } else if (kind == 2u) {
        uint masked = raw & mask_bits(bits);
        uint sign = 1u << (bits - 1u);
        uint magnitude = masked;
        if ((magnitude & sign) != 0u) {
            magnitude = ((~magnitude) + 1u) & mask_bits(bits);
        }
        float value = unorm_to_float(magnitude, bits - 1u);
        result = (masked & sign) != 0u ? -value : value;
    } else if (kind == 3u) {
        result = (bits == 16u) ? f16tof32(raw & 0xFFFFu) : asfloat(raw);
    } else if (kind == 4u) {
        result = decode_ufloat(raw, bits);
    }
    return result;
}

void pack_float_channel(inout uint4 words, uint desc, float value) {
    if (desc == 0u) return;
    uint kind, bits, offset;
    unpack_desc(desc, kind, bits, offset);
    put_bits(words, offset, bits, encode_float_value(value, kind, bits));
}

void pack_raw_channel(inout uint4 words, uint desc, uint value) {
    if (desc == 0u) return;
    uint kind, bits, offset;
    unpack_desc(desc, kind, bits, offset);
    put_bits(words, offset, bits, value & mask_bits(bits));
}

float decode_float_channel(uint4 words, uint desc, float missing) {
    if (desc == 0u) return missing;
    uint kind, bits, offset;
    unpack_desc(desc, kind, bits, offset);
    return decode_float_value(extract_bits(words, offset, bits), kind, bits);
}

uint decode_raw_channel(uint4 words, uint desc) {
    if (desc == 0u) return 0u;
    uint kind, bits, offset;
    unpack_desc(desc, kind, bits, offset);
    return extract_bits(words, offset, bits);
}

int decode_signed_channel(uint4 words, uint desc) {
    if (desc == 0u) return 0;
    uint kind, bits, offset;
    unpack_desc(desc, kind, bits, offset);
    uint raw = extract_bits(words, offset, bits);
    if (bits < 32u && (raw & (1u << (bits - 1u))) != 0u) {
        return int(raw | ~mask_bits(bits));
    }
    return int(raw);
}

uint4 load_canonical(ByteAddressBuffer src, uint byte_offset, uint texel_bytes) {
    uint4 words = uint4(0u, 0u, 0u, 0u);
    if (texel_bytes <= 2u) {
        uint aligned = byte_offset & ~3u;
        uint word = src.Load(aligned);
        uint shift = (byte_offset & 3u) * 8u;
        words.x = (word >> shift) & mask_bits(texel_bytes * 8u);
    } else {
        words.x = src.Load(byte_offset);
        if (texel_bytes >= 8u) words.y = src.Load(byte_offset + 4u);
        if (texel_bytes >= 16u) {
            words.z = src.Load(byte_offset + 8u);
            words.w = src.Load(byte_offset + 12u);
        }
    }
    return words;
}

void store_texel_words(RWStructuredBuffer<uint> dst, uint byte_base, uint texel_bytes, uint index, uint4 words) {
    uint base_word = byte_base >> 2u;
    uint words_per_texel = max(texel_bytes >> 2u, 1u);
    uint target = base_word + index * words_per_texel;
    dst[target] = words.x;
    if (words_per_texel >= 2u) dst[target + 1u] = words.y;
    if (words_per_texel >= 4u) {
        dst[target + 2u] = words.z;
        dst[target + 3u] = words.w;
    }
}

uint dispatch_index(uint3 tid) {
    return tid.x + tid.y * p_pad0;
}
