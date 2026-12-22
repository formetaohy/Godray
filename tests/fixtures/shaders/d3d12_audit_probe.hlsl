struct VSIn {
    float3 position : POSITION;
    float2 uv : TEXCOORD0;
};

struct VSOut {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

VSOut vs_main(VSIn input) {
    VSOut output;
    output.position = float4(input.position.xy, 0.5, 1.0);
    output.uv = input.uv;
    return output;
}

float4 ps_main(VSOut input) : SV_Target {
    return float4(input.uv, 0.5, 1.0);
}
