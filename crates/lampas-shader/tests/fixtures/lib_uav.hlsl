struct Payload {
    int value;
};

RWStructuredBuffer<uint> output : register(u0);

[shader("raygeneration")]
void RayGen() {
    output[0] = 7;
}
