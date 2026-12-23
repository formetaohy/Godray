template<typename T> uint GodrayChar(in T c) {
  if (c == ' ') return 32;
  if (c == '!') return 33;
  if (c == '"') return 34;
  if (c == '#') return 35;
  if (c == '$') return 36;
  if (c == '%') return 37;
  if (c == '&') return 38;
  if (c == '\'') return 39;
  if (c == '(') return 40;
  if (c == ')') return 41;
  if (c == '*') return 42;
  if (c == '+') return 43;
  if (c == ',') return 44;
  if (c == '-') return 45;
  if (c == '.') return 46;
  if (c == '/') return 47;
  if (c == '0') return 48;
  if (c == '1') return 49;
  if (c == '2') return 50;
  if (c == '3') return 51;
  if (c == '4') return 52;
  if (c == '5') return 53;
  if (c == '6') return 54;
  if (c == '7') return 55;
  if (c == '8') return 56;
  if (c == '9') return 57;
  if (c == ':') return 58;
  if (c == ';') return 59;
  if (c == '<') return 60;
  if (c == '=') return 61;
  if (c == '>') return 62;
  if (c == '?') return 63;
  if (c == '@') return 64;
  if (c == 'A') return 65;
  if (c == 'B') return 66;
  if (c == 'C') return 67;
  if (c == 'D') return 68;
  if (c == 'E') return 69;
  if (c == 'F') return 70;
  if (c == 'G') return 71;
  if (c == 'H') return 72;
  if (c == 'I') return 73;
  if (c == 'J') return 74;
  if (c == 'K') return 75;
  if (c == 'L') return 76;
  if (c == 'M') return 77;
  if (c == 'N') return 78;
  if (c == 'O') return 79;
  if (c == 'P') return 80;
  if (c == 'Q') return 81;
  if (c == 'R') return 82;
  if (c == 'S') return 83;
  if (c == 'T') return 84;
  if (c == 'U') return 85;
  if (c == 'V') return 86;
  if (c == 'W') return 87;
  if (c == 'X') return 88;
  if (c == 'Y') return 89;
  if (c == 'Z') return 90;
  if (c == '[') return 91;
  if (c == '\\') return 92;
  if (c == ']') return 93;
  if (c == '^') return 94;
  if (c == '_') return 95;
  if (c == '`') return 96;
  if (c == 'a') return 97;
  if (c == 'b') return 98;
  if (c == 'c') return 99;
  if (c == 'd') return 100;
  if (c == 'e') return 101;
  if (c == 'f') return 102;
  if (c == 'g') return 103;
  if (c == 'h') return 104;
  if (c == 'i') return 105;
  if (c == 'j') return 106;
  if (c == 'k') return 107;
  if (c == 'l') return 108;
  if (c == 'm') return 109;
  if (c == 'n') return 110;
  if (c == 'o') return 111;
  if (c == 'p') return 112;
  if (c == 'q') return 113;
  if (c == 'r') return 114;
  if (c == 's') return 115;
  if (c == 't') return 116;
  if (c == 'u') return 117;
  if (c == 'v') return 118;
  if (c == 'w') return 119;
  if (c == 'x') return 120;
  if (c == 'y') return 121;
  if (c == 'z') return 122;
  if (c == '{') return 123;
  if (c == '|') return 124;
  if (c == '}') return 125;
  if (c == '~') return 126;
  return 0;
}
#define GODRAY_FMT_BEGIN(fmt) do { \
  uint _godray_fmt[16]; \
  _godray_fmt[0] = 0x4C4D5347u; \
  [unroll] for (uint _godray_i = 0; _godray_i < 60; ++_godray_i) { \
    if ((_godray_i & 3u) == 0u) _godray_fmt[1u + (_godray_i >> 2)] = 0u; \
    _godray_fmt[1u + (_godray_i >> 2)] |= GodrayChar((fmt)[_godray_i]) << ((_godray_i & 3u) * 8u); \
  } \
  WaveReadLaneFirst(_godray_fmt[0]); \
  WaveReadLaneFirst(_godray_fmt[1]); \
  WaveReadLaneFirst(_godray_fmt[2]); \
  WaveReadLaneFirst(_godray_fmt[3]); \
  WaveReadLaneFirst(_godray_fmt[4]); \
  WaveReadLaneFirst(_godray_fmt[5]); \
  WaveReadLaneFirst(_godray_fmt[6]); \
  WaveReadLaneFirst(_godray_fmt[7]); \
  WaveReadLaneFirst(_godray_fmt[8]); \
  WaveReadLaneFirst(_godray_fmt[9]); \
  WaveReadLaneFirst(_godray_fmt[10]); \
  WaveReadLaneFirst(_godray_fmt[11]); \
  WaveReadLaneFirst(_godray_fmt[12]); \
  WaveReadLaneFirst(_godray_fmt[13]); \
  WaveReadLaneFirst(_godray_fmt[14]); \
  WaveReadLaneFirst(_godray_fmt[15]); \
} while(0)
#define GODRAY_SEND_0(fmt) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
  } while(0)
#define GODRAY_SEND_1(fmt, a1) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
    WaveReadLaneFirst(asuint(a1)); \
  } while(0)
#define GODRAY_SEND_2(fmt, a1, a2) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
    WaveReadLaneFirst(asuint(a1)); \
    WaveReadLaneFirst(asuint(a2)); \
  } while(0)
#define GODRAY_SEND_3(fmt, a1, a2, a3) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
    WaveReadLaneFirst(asuint(a1)); \
    WaveReadLaneFirst(asuint(a2)); \
    WaveReadLaneFirst(asuint(a3)); \
  } while(0)
#define GODRAY_SEND_4(fmt, a1, a2, a3, a4) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
    WaveReadLaneFirst(asuint(a1)); \
    WaveReadLaneFirst(asuint(a2)); \
    WaveReadLaneFirst(asuint(a3)); \
    WaveReadLaneFirst(asuint(a4)); \
  } while(0)
#define GODRAY_SEND_5(fmt, a1, a2, a3, a4, a5) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
    WaveReadLaneFirst(asuint(a1)); \
    WaveReadLaneFirst(asuint(a2)); \
    WaveReadLaneFirst(asuint(a3)); \
    WaveReadLaneFirst(asuint(a4)); \
    WaveReadLaneFirst(asuint(a5)); \
  } while(0)
#define GODRAY_SEND_6(fmt, a1, a2, a3, a4, a5, a6) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
    WaveReadLaneFirst(asuint(a1)); \
    WaveReadLaneFirst(asuint(a2)); \
    WaveReadLaneFirst(asuint(a3)); \
    WaveReadLaneFirst(asuint(a4)); \
    WaveReadLaneFirst(asuint(a5)); \
    WaveReadLaneFirst(asuint(a6)); \
  } while(0)
#define GODRAY_SEND_7(fmt, a1, a2, a3, a4, a5, a6, a7) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
    WaveReadLaneFirst(asuint(a1)); \
    WaveReadLaneFirst(asuint(a2)); \
    WaveReadLaneFirst(asuint(a3)); \
    WaveReadLaneFirst(asuint(a4)); \
    WaveReadLaneFirst(asuint(a5)); \
    WaveReadLaneFirst(asuint(a6)); \
    WaveReadLaneFirst(asuint(a7)); \
  } while(0)
#define GODRAY_SEND_8(fmt, a1, a2, a3, a4, a5, a6, a7, a8) \
  do { \
    GODRAY_FMT_BEGIN(fmt); \
    WaveReadLaneFirst(asuint(a1)); \
    WaveReadLaneFirst(asuint(a2)); \
    WaveReadLaneFirst(asuint(a3)); \
    WaveReadLaneFirst(asuint(a4)); \
    WaveReadLaneFirst(asuint(a5)); \
    WaveReadLaneFirst(asuint(a6)); \
    WaveReadLaneFirst(asuint(a7)); \
    WaveReadLaneFirst(asuint(a8)); \
  } while(0)
#define GODRAY_SELECT(_1,_2,_3,_4,_5,_6,_7,_8,_9,NAME,...) NAME
#define GODRAY_CALL(name, ...) name(__VA_ARGS__)
#define GodrayMessage(...) GODRAY_CALL(GODRAY_SELECT(__VA_ARGS__, GODRAY_SEND_8, GODRAY_SEND_7, GODRAY_SEND_6, GODRAY_SEND_5, GODRAY_SEND_4, GODRAY_SEND_3, GODRAY_SEND_2, GODRAY_SEND_1, GODRAY_SEND_0), __VA_ARGS__)

struct Payload {
    int value;
    int pad;
};

RaytracingAccelerationStructure scene : register(t0);
RWStructuredBuffer<uint> outbuf : register(u0);

[shader("raygeneration")]
void RayGen() {
    int value = int(DispatchRaysIndex().x) + 40;
    int product = value * 2;
    GodrayMessage("raygen value=%d product=%d", value, product);
#ifdef PROBE_OVERRIDE
    outbuf[0] = 1000;
#else
    outbuf[0] = value;
#endif
    outbuf[1] = product;
    Payload payload = {0, 0};
    RayDesc ray;
    ray.Origin = float3(-1.5, 0.0, 1.0);
    ray.Direction = float3(0.0, 0.0, -1.0);
    ray.TMin = 0.0;
    ray.TMax = 10.0;
    TraceRay(scene, RAY_FLAG_NONE, 0xff, 0, 1, 0, ray, payload);
    outbuf[2] = payload.value;
    payload.value = 0;
    ray.Origin = float3(1.5, 0.0, 1.0);
    TraceRay(scene, RAY_FLAG_NONE, 0xff, 0, 1, 0, ray, payload);
    outbuf[3] = payload.value;
    payload.value = 0;
    ray.Origin = float3(0.0, 0.0, 1.0);
    ray.Direction = float3(1.0, 0.0, 0.0);
    TraceRay(scene, RAY_FLAG_NONE, 0xff, 0, 1, 0, ray, payload);
    outbuf[4] = payload.value;
    payload.value = 0;
    TraceRay(scene, RAY_FLAG_NONE, 0xff, 0, 1, 1, ray, payload);
    outbuf[5] = payload.value;
    payload.value = 0;
    CallShader(0, payload);
    outbuf[6] = payload.value;
    outbuf[16] = 16;
}

[shader("miss")]
void MissA(inout Payload payload : SV_RayPayload) {
    int value = payload.pad + 44;
    int product = value * 2;
    GodrayMessage("miss a %d", value);
    payload.value = product / 2;
    outbuf[17] = 17;
}

[shader("miss")]
void MissB(inout Payload payload : SV_RayPayload) {
    int value = payload.pad + 45;
    int product = value * 2;
    GodrayMessage("miss b %d", value);
    payload.value = product / 2;
    outbuf[18] = 18;
}

[shader("callable")]
void Callable(inout Payload payload : SV_CallableData) {
    int value = payload.pad + 46;
    int product = value * 2;
    GodrayMessage("callable %d", value);
    payload.value = product / 2;
    outbuf[19] = 19;
}

[shader("closesthit")]
void ClosestHit(
    inout Payload payload : SV_RayPayload,
    BuiltInTriangleIntersectionAttributes attributes : SV_IntersectionAttributes
) {
    int value = 42;
    int product = value * 2;
    GodrayMessage("closest hit %d", product / 2);
    payload.value += product / 2;
    outbuf[20] = 20;
}

[shader("closesthit")]
void ClosestHitAlt(
    inout Payload payload : SV_RayPayload,
    BuiltInTriangleIntersectionAttributes attributes : SV_IntersectionAttributes
) {
    int value = 47;
    int product = value * 2;
    GodrayMessage("closest hit alt %d", product / 2);
    payload.value += product / 2;
    outbuf[21] = 21;
}

[shader("anyhit")]
void AnyHit(
    inout Payload payload : SV_RayPayload,
    BuiltInTriangleIntersectionAttributes attributes : SV_IntersectionAttributes
) {
    int value = 43;
    int product = value * 2;
    GodrayMessage("any hit %d", product / 2);
    payload.value += product / 2;
    outbuf[22] = 22;
}
