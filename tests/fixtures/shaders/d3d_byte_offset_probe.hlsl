Buffer<float> input : register(t0);
RWBuffer<float> output : register(u0);

[numthreads(4, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    output[id.x] = input[id.x] * 2.0 + 1.0;
}
