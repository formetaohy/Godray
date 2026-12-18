struct VOut {
    float4 pos : SV_Position;
    float4 color : COLOR0;
};

struct PatchConst {
    float edges[4] : SV_TessFactor;
    float inside[2] : SV_InsideTessFactor;
};

[domain("quad")]
VOut ds_main(
    PatchConst factors,
    const OutputPatch<VOut, 4> patch,
    float2 uv : SV_DomainLocation,
    uint id : SV_PrimitiveID
) {
    VOut a = patch[0];
    VOut b = patch[1];
    VOut c = patch[2];
    VOut d = patch[3];
    VOut o;
    o.pos = lerp(lerp(a.pos, b.pos, uv.x), lerp(d.pos, c.pos, uv.x), uv.y);
    o.color = float4(uv.x, uv.y, 0.5, 1.0);
    printf("domain patch=%d uv=%.2f,%.2f", id, uv.x, uv.y);
    return o;
}
