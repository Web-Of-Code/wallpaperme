// Particle field: particles spring toward drifting home positions, scatter away from
// the cursor, and ride a shockwave ring on click. Drawn additively into a fading
// HDR buffer for short light trails.

cbuffer P : register(b0)
{
    float2 screen;
    float2 cursor;
    float dt;
    float time;
    float cursorOn;
    float scale;
    float2 click;
    float clickAge;
    float count;
};

struct Particle
{
    float2 pos;
    float2 vel;
    float2 home;
    float seed;
    float pad;
};

RWStructuredBuffer<Particle> rw : register(u0);
StructuredBuffer<Particle> parts : register(t0);
Texture2D<float4> accum : register(t1);

[numthreads(256, 1, 1)]
void cs_update(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= (uint)count) return;
    Particle p = rw[id.x];

    float2 drift = float2(
        sin(p.home.y * 0.004 + time * 0.35 + p.seed * 6.28),
        cos(p.home.x * 0.0035 + time * 0.27 + p.seed * 3.1));
    float2 target = p.home + drift * 22.0 * scale;
    float2 acc = (target - p.pos) * 5.0;

    if (cursorOn > 0.5)
    {
        float2 d = p.pos - cursor;
        float r = length(d);
        float R = 190.0 * scale;
        if (r < R && r > 0.001)
        {
            float k = 1.0 - r / R;
            acc += d / r * k * k * 9000.0 * scale;
        }
    }

    if (clickAge < 2.0)
    {
        float2 d = p.pos - click;
        float r = length(d) + 0.001;
        float ring = clickAge * 950.0 * scale;
        float w = exp(-pow((r - ring) / (45.0 * scale), 2.0));
        acc += d / r * w * 26000.0 * scale * exp(-clickAge * 2.2);
    }

    p.vel = (p.vel + acc * dt) * exp(-3.2 * dt);
    p.pos += p.vel * dt;
    rw[id.x] = p;
}

struct PV
{
    float4 pos : SV_Position;
    float2 q : TEXCOORD0;
    float3 col : COLOR0;
};

PV vs_particle(uint id : SV_VertexID)
{
    const float2 corners[6] = {
        float2(-1, -1), float2(1, -1), float2(-1, 1),
        float2(-1, 1), float2(1, -1), float2(1, 1)
    };
    PV o;
    Particle p = parts[id / 6];
    float2 c = corners[id % 6];
    float speed = length(p.vel);
    float t = saturate(speed / (650.0 * scale));
    float size = (2.0 + 2.2 * t) * scale;
    float2 px = p.pos + c * size;
    o.pos = float4(px / screen * float2(2, -2) + float2(-1, 1), 0, 1);
    o.q = c;
    float3 base = lerp(BLUE * 0.6, TEAL * 0.75, p.seed);
    o.col = lerp(base, MAGENTA * 1.8 + 0.2, t) * (1.1 + 1.2 * t);
    return o;
}

float4 ps_particle(PV i) : SV_Target
{
    float f = saturate(1.0 - dot(i.q, i.q));
    return float4(i.col * f * f, 1);
}

// Multiplied into the trail buffer each frame (blend: dest *= src).
float4 ps_fade(VOut i) : SV_Target
{
    float f = exp(-dt * 7.0);
    return float4(f, f, f, 1);
}

float4 ps_composite(VOut i) : SV_Target
{
    float3 c = accum.SampleLevel(samp, i.uv, 0).rgb;
    c = 1.0 - exp(-c * 1.4);
    float3 bg = lerp(float3(0.010, 0.012, 0.045), float3(0.028, 0.010, 0.050), i.uv.y);
    float2 v = i.uv - 0.5;
    float vig = 1.0 - dot(v, v) * 0.6;
    float3 o = (bg + c) * vig;
    o += (hash12(i.pos.xy + time * 60.0) - 0.5) / 255.0;
    return float4(o, 1);
}
