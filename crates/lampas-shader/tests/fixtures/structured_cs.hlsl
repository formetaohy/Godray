struct Particle {
    float3 pos;
    float age;
    uint flags;
    uint weights[2];
};

StructuredBuffer<Particle> particles : register(t0, space1);
RWStructuredBuffer<Particle> results : register(u0, space1);
StructuredBuffer<float4> weights : register(t1);
RWStructuredBuffer<uint> counts : register(u1);

[numthreads(4, 1, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    Particle p = particles[tid.x];
    p.age += weights[tid.x].x + float(p.weights[1]);
    results[tid.x] = p;
    counts[tid.x] = p.flags;
}
