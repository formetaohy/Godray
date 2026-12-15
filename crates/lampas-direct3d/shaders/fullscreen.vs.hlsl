struct VSOut {
    float4 position : SV_Position;
};

VSOut main(uint id : SV_VertexID) {
    float2 corner = float2((id == 1u) ? 3.0 : -1.0, (id == 2u) ? 3.0 : -1.0);
    VSOut output;
    output.position = float4(corner, 0.0, 1.0);
    return output;
}
