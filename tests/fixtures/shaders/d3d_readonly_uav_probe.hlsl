RWStructuredBuffer<uint> input : register(u0);
RWStructuredBuffer<uint> output : register(u1);

[numthreads(1, 1, 1)]
void main() {
    output[0] = input[0] + 1u;
}
