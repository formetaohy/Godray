struct VOut {
    float4 pos : SV_Position;
    float4 color : COLOR0;
};

VOut vs_main(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    uint corner = vertex % 6;
    float2 p = float2(-1.0, -1.0);
    if (corner == 1) {
        p = float2(-1.0, 1.0);
    } else if (corner == 2) {
        p = float2(1.0, -1.0);
    } else if (corner == 3) {
        p = float2(1.0, -1.0);
    } else if (corner == 4) {
        p = float2(-1.0, 1.0);
    } else if (corner == 5) {
        p = float2(1.0, 1.0);
    }
    VOut o;
    o.pos = float4(p, 0.5, 1.0);
    o.color = float4(p * 0.5 + 0.5, 0.0, 1.0);
    return o;
}

float4 ps_main(VOut input) : SV_Target {
    printf("pixel %.1f,%.1f red=%.2f count=%d", input.pos.x, input.pos.y, input.color.r, 7);
    return input.color;
}
