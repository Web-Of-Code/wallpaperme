// Shared prelude for every WallPaperME shader.

struct VOut
{
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

// Fullscreen triangle from SV_VertexID; uv origin top-left, y down.
VOut vs_full(uint id : SV_VertexID)
{
    VOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}

SamplerState samp : register(s0);

// Brand colours from the WallPaperME logo.
static const float3 TEAL = float3(0.00, 0.90, 0.78);
static const float3 BLUE = float3(0.04, 0.24, 1.00);
static const float3 INDIGO = float3(0.10, 0.05, 0.55);
static const float3 MAGENTA = float3(1.00, 0.04, 0.55);

float hash12(float2 p)
{
    float3 p3 = frac(p.xyx * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return frac((p3.x + p3.y) * p3.z);
}
