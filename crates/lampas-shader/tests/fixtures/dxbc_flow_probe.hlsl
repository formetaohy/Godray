cbuffer Frame : register(b0) {
    float4x4 partial;
    float4 values[8];
    float4 tail;
};

float4 main(float4 position : SV_Position, nointerpolation int selector : TEXCOORD0) : SV_Target {
    float4 acc = tail + position;
    acc.xy += partial[0].xy + partial[1].xy;
    for (int i = 0; i < 4; i++) {
        acc += values[i];
    }
    int idx = selector & 7;
    int j = 0;
    while (j < 3) {
        acc += values[idx];
        idx = (idx + 1) & 7;
        j++;
    }
    int branchIdx;
    if (selector & 1) {
        branchIdx = selector & 3;
    } else {
        branchIdx = (selector & 3) + 4;
    }
    acc += values[branchIdx];
    return acc;
}
