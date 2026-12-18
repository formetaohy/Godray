cbuffer Frame : register(b0) {
    float4x4 col_mul;
    row_major float4x4 row_mul;
    row_major float4x4 row_vec;
    float4 input;
};
float4 main(float4 position : SV_Position) : SV_Target {
    float4 p = position + input;
    return mul(col_mul, p) + mul(row_mul, p) + mul(p, row_vec);
}
