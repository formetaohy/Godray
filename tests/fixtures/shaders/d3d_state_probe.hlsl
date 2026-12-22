cbuffer Params : register(b0) {
    float4 paramsColor;
    float paramsZ;
    uint paramsReversed;
    uint paramsPadding0;
    uint paramsPadding1;
};

struct VOut {
    float4 position : SV_Position;
    float4 color : COLOR0;
};

VOut vs_main(uint vertex : SV_VertexID) {
    uint index = paramsReversed != 0u ? 2u - vertex : vertex;
    float2 position;
    if (index == 0u) {
        position = float2(-1.0, -1.0);
    } else if (index == 1u) {
        position = float2(-1.0, 3.0);
    } else {
        position = float2(3.0, -1.0);
    }
    VOut result;
    result.position = float4(position, paramsZ, 1.0);
    result.color = paramsColor;
    return result;
}

float4 ps_main(VOut input) : SV_Target {
    return input.color;
}

struct MrtOut {
    float4 color0 : SV_Target0;
    float4 color1 : SV_Target1;
};

MrtOut ps_mrt_main(VOut input) {
    MrtOut result;
    result.color0 = input.color;
    result.color1 = input.color;
    return result;
}
