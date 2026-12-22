struct VOut {
    float4 pos : SV_Position;
    float4 color : COLOR0;
};

VOut vs_main(uint vertex : SV_VertexID) {
    float2 position = float2(-1.0, -1.0);
    if (vertex == 1u) {
        position = float2(-1.0, 3.0);
    } else if (vertex >= 2u) {
        position = float2(3.0, -1.0);
    }
    VOut output;
    output.pos = float4(position, 0.5, 1.0);
    output.color = float4(0.25, 0.5, 0.75, 1.0);
    return output;
}

float4 ps_main(VOut input) : SV_Target {
    printf("pixel %.1f,%.1f count=%d", input.pos.x, input.pos.y, 7);
    return input.color;
}

[numthreads(4, 1, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    printf("dxbc compute %d,%d,%d", id.x, id.y, id.z);
}
