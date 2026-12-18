struct VOut {
    float4 pos : SV_Position;
    float4 color : COLOR0;
};

struct PatchConst {
    float edges[4] : SV_TessFactor;
    float inside[2] : SV_InsideTessFactor;
};

VOut vs_main(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    float v = float(vertex);
    float i = float(instance);
    VOut o;
    o.pos = float4(v * 0.25 + i * 0.125 + 0.0625, v * -0.5 + i * 0.25 + 0.03125, v * 0.125 + i * 0.5, 1.0);
    o.color = float4(v * 0.1 + 0.5, i * 0.2 + 0.125, v * 0.05 + i * 0.0625, 1.0);
    return o;
}

PatchConst patch_main(InputPatch<VOut, 4> input) {
    PatchConst pc;
    pc.edges[0] = 2.5;
    pc.edges[1] = 3.0;
    pc.edges[2] = 2.5;
    pc.edges[3] = 3.0;
    pc.inside[0] = 3.0;
    pc.inside[1] = 4.0;
    return pc;
}

[domain("quad")]
[partitioning("fractional_even")]
[outputtopology("triangle_cw")]
[outputcontrolpoints(4)]
[patchconstantfunc("patch_main")]
VOut hs_main(InputPatch<VOut, 4> input, uint point_id : SV_OutputControlPointID, uint patch : SV_PrimitiveID) {
    VOut o;
    float p = float(point_id);
    o.pos = input[point_id].pos + float4(float(patch) * 0.0625, p * 0.03125 + p * p * 0.0078125, 0.125, 0.0);
    o.color = input[point_id].color;
    return o;
}

[domain("quad")]
VOut ds_main(PatchConst factors, const OutputPatch<VOut, 4> patch, float2 uv : SV_DomainLocation, uint id : SV_PrimitiveID) {
    VOut a = patch[0];
    VOut b = patch[1];
    VOut c = patch[2];
    VOut d = patch[3];
    VOut o;
    o.pos = a.pos * ((1.0 - uv.x) * (1.0 - uv.y))
        + b.pos * (uv.x * (1.0 - uv.y))
        + c.pos * (uv.x * uv.y)
        + d.pos * ((1.0 - uv.x) * uv.y)
        + float4(float(id) * 0.015625, 0.0, 0.0, 0.0);
    o.color = float4(uv.x, uv.y, float(id) * 0.03125, 1.0);
    return o;
}

[maxvertexcount(3)]
void gs_main(triangle VOut input[3], inout TriangleStream<VOut> stream) {
    for (uint i = 0; i < 3; ++i) {
        VOut o;
        o.pos = input[i].pos + float4(0.0078125, 0.0, 0.25, 0.0);
        o.color = input[i].color;
        stream.Append(o);
    }
    stream.RestartStrip();
}

float4 ps_main(VOut input) : SV_Target {
    return input.color;
}

struct AutoIn {
    float4 pos : SV_Position;
    float4 color : COLOR0;
};

struct AutoOut {
    float4 pos : POSITION;
    float4 color : COLOR0;
};

AutoIn auto_vs_main(uint vertex : SV_VertexID) {
    AutoIn o;
    float v = float(vertex);
    o.pos = float4(v * 0.25 + 0.0625, v * -0.5 + 0.03125, v * 0.125, 1.0);
    o.color = float4(v * 0.1 + 0.5, 0.125, v * 0.05, 1.0);
    return o;
}

[maxvertexcount(3)]
void auto_gs_main(triangle AutoIn input[3], inout TriangleStream<AutoOut> stream) {
    for (uint i = 0; i < 3; ++i) {
        AutoOut o;
        o.pos = input[i].pos + float4(0.0078125, 0.0, 0.25, 0.0);
        o.color = input[i].color;
        stream.Append(o);
    }
    stream.RestartStrip();
}

AutoOut auto_draw_vs_main(AutoOut input, uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    AutoOut o;
    float v = float(vertex);
    float i = float(instance);
    o.pos = input.pos + float4(v * 0.125 + i * 0.0625, v * -0.25 + i * 0.125, v * 0.0625 + i * 0.25, 0.0);
    o.color = input.color + float4(v * 0.01, i * 0.02, 0.125, 0.0);
    return o;
}

float4 auto_ps_main(AutoOut input) : SV_Target {
    return input.color;
}
