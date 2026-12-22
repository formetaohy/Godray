RWStructuredBuffer<uint> output : register(u0);

[numthreads(4, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint value = 0x1000u + id.x;
    if (dx::IsDebuggingEnabled()) {
        DebugBreak();
    }
    output[id.x] = value;
    DebugBreak();
    output[id.x + 4] = value + 1u;
}
