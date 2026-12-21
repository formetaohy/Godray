#include "../../crates/lampas-shader/tests/fixtures/lampas_message.hlsl"

struct VOut {
    float4 pos : SV_Position;
    float4 color : COLOR0;
};

VOut vs_main(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    LampasMessage("dxil vertex %d %d", int(vertex), int(instance));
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
    LampasMessage("dxil pixel %.1f,%.1f count=%d", input.pos.x, input.pos.y, 7);
    return input.color;
}

[numthreads(4, 1, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    LampasMessage("dxil compute %d,%d,%d", id.x, id.y, id.z);
    LampasMessage("dxil literal %%");
}
