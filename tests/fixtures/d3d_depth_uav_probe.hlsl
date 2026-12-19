#if defined(DEPTH_UINT2) || defined(STENCIL_PLANE)
RWTexture2D<uint2> output_uav : register(u0);
#else
RWTexture2D<float> output_uav : register(u0);
#endif

cbuffer Params : register(b0) {
    uint width;
    uint height;
    uint mode;
    uint frame;
};

[numthreads(8, 8, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= width || tid.y >= height) {
        return;
    }
    uint index = tid.y * width + tid.x;
    float depth = float(index + 1u) / 256.0f + float(frame & 3u) * 0.2f;
#ifdef DEPTH_UINT2
    uint stencil = (index * 3u + frame * 17u + 1u) & 0xFFu;
    if (mode == 0u) {
        output_uav[uint2(tid.x, tid.y)] = uint2(asuint(depth), stencil);
    } else {
        output_uav[uint2(tid.x, tid.y)] = uint2(0u, stencil);
    }
#elif defined(STENCIL_PLANE)
    uint stencil = (index * 3u + frame * 17u + 1u) & 0xFFu;
    output_uav[uint2(tid.x, tid.y)] = uint2(0u, stencil);
#else
    output_uav[uint2(tid.x, tid.y)] = depth;
#endif
}
