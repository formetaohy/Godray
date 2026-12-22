struct PixelIn {
    float4 position : SV_Position;
    float4 color : COLOR0;
};

float4 PSMain(PixelIn input) : SV_Target {
    return input.color;
}
