struct VOut {
    float4 pos : SV_Position;
    float4 color : COLOR0;
};

struct PatchConst {
    float edges[4] : SV_TessFactor;
    float inside[2] : SV_InsideTessFactor;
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
    printf("vertex %d instance %d x=%.2f", vertex, instance, o.pos.x);
    return o;
}

PatchConst patch_main(InputPatch<VOut, 4> input) {
    PatchConst pc;
    pc.edges[0] = 2.0;
    pc.edges[1] = 2.0;
    pc.edges[2] = 2.0;
    pc.edges[3] = 2.0;
    pc.inside[0] = 1.0;
    pc.inside[1] = 1.0;
    return pc;
}

[domain("quad")]
[partitioning("fractional_even")]
[outputtopology("triangle_cw")]
[outputcontrolpoints(4)]
[patchconstantfunc("patch_main")]
VOut hs_main(
    InputPatch<VOut, 4> input,
    uint point_id : SV_OutputControlPointID,
    uint patch : SV_PrimitiveID
) {
    VOut o = input[point_id];
    return o;
}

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

[maxvertexcount(3)]
void gs_main(
    triangle VOut input[3],
    inout TriangleStream<VOut> stream,
    uint primitive : SV_PrimitiveID
) {
    printf("geometry primitive=%d", primitive);
    printf("geometry literal %% no args");
    for (uint i = 0; i < 3; ++i) {
        VOut o = input[i];
        o.pos = o.pos + float4(0.0, 0.0, 0.25, 0.0);
        stream.Append(o);
    }
    stream.RestartStrip();
}

float4 ps_main(VOut input) : SV_Target {
    printf("pixel x=%.1f y=%.1f r=%.2f", input.pos.x, input.pos.y, input.color.r);
    return input.color;
}

[numthreads(2, 1, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    printf("compute %d,%d,%d", id.x, id.y, id.z);
    printf("compute literal %% count=%u", 9);
}
