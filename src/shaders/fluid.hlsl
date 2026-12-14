// Fluid ink: stable-fluids solver (curl, vorticity, divergence, Jacobi pressure,
// gradient subtract, semi-Lagrangian advection) plus dye display.
// Velocity is stored in sim texels per second, y down.

cbuffer P : register(b0)
{
    float2 texel;   // 1 / size of the grid sampled for neighbours
    float dt;
    float value;    // dissipation, decay or curl strength, per pass
    float2 center;  // splat centre (uv)
    float radius;
    float aspect;
    float4 color;   // splat colour, or velocity in xy
    float4 extra;   // x = time
};

Texture2D<float4> tA : register(t0);
Texture2D<float4> tB : register(t1);

float4 SA(float2 uv) { return tA.SampleLevel(samp, uv, 0); }
float4 SB(float2 uv) { return tB.SampleLevel(samp, uv, 0); }

static const float2 DX = float2(1, 0);
static const float2 DY = float2(0, 1);

float4 ps_splat(VOut i) : SV_Target
{
    float2 p = i.uv - center;
    p.x *= aspect;
    float3 s = exp(-dot(p, p) / radius) * color.rgb;
    return float4(SA(i.uv).rgb + s, 1);
}

// tA = velocity, tB = quantity to move.
float4 ps_advect(VOut i) : SV_Target
{
    float2 coord = i.uv - dt * SA(i.uv).xy * texel;
    return SB(coord) / (1.0 + value * dt);
}

float4 ps_curl(VOut i) : SV_Target
{
    float2 x = DX * texel.x, y = DY * texel.y;
    float L = SA(i.uv - x).y, R = SA(i.uv + x).y;
    float T = SA(i.uv + y).x, B = SA(i.uv - y).x;
    return float4(0.5 * (R - L - T + B), 0, 0, 1);
}

// tA = velocity, tB = curl.
float4 ps_vorticity(VOut i) : SV_Target
{
    float2 x = DX * texel.x, y = DY * texel.y;
    float L = SB(i.uv - x).x, R = SB(i.uv + x).x;
    float T = SB(i.uv + y).x, B = SB(i.uv - y).x;
    float C = SB(i.uv).x;
    float2 f = 0.5 * float2(abs(T) - abs(B), abs(R) - abs(L));
    f /= length(f) + 0.0001;
    f *= value * C;
    f.y *= -1.0;
    float2 v = SA(i.uv).xy + f * dt;
    return float4(clamp(v, -1000.0, 1000.0), 0, 1);
}

float4 ps_divergence(VOut i) : SV_Target
{
    float2 x = DX * texel.x, y = DY * texel.y;
    float L = SA(i.uv - x).x, R = SA(i.uv + x).x;
    float T = SA(i.uv + y).y, B = SA(i.uv - y).y;
    float2 C = SA(i.uv).xy;
    if (i.uv.x - texel.x < 0.0) L = -C.x;
    if (i.uv.x + texel.x > 1.0) R = -C.x;
    if (i.uv.y + texel.y > 1.0) T = -C.y;
    if (i.uv.y - texel.y < 0.0) B = -C.y;
    return float4(0.5 * (R - L + T - B), 0, 0, 1);
}

float4 ps_scale(VOut i) : SV_Target
{
    return SA(i.uv) * value;
}

// tA = pressure, tB = divergence.
float4 ps_pressure(VOut i) : SV_Target
{
    float2 x = DX * texel.x, y = DY * texel.y;
    float L = SA(i.uv - x).x, R = SA(i.uv + x).x;
    float T = SA(i.uv + y).x, B = SA(i.uv - y).x;
    float d = SB(i.uv).x;
    return float4((L + R + B + T - d) * 0.25, 0, 0, 1);
}

// tA = pressure, tB = velocity.
float4 ps_gradient(VOut i) : SV_Target
{
    float2 x = DX * texel.x, y = DY * texel.y;
    float L = SA(i.uv - x).x, R = SA(i.uv + x).x;
    float T = SA(i.uv + y).x, B = SA(i.uv - y).x;
    float2 v = SB(i.uv).xy - float2(R - L, T - B);
    return float4(v, 0, 1);
}

// tA = dye.
float4 ps_display(VOut i) : SV_Target
{
    float2 x = DX * texel.x, y = DY * texel.y;
    float3 c = SA(i.uv).rgb;
    float3 l = SA(i.uv - x).rgb, r = SA(i.uv + x).rgb;
    float3 t = SA(i.uv + y).rgb, b = SA(i.uv - y).rgb;
    float dx = length(r) - length(l), dy = length(t) - length(b);
    float3 n = normalize(float3(dx, dy, length(texel)));
    float diffuse = clamp(dot(n, float3(0, 0, 1)) + 0.7, 0.7, 1.0);
    c *= diffuse;
    c = 1.0 - exp(-c * 2.4);

    float3 bg = lerp(float3(0.016, 0.012, 0.055), float3(0.005, 0.022, 0.065), i.uv.y);
    float2 v = i.uv - 0.5;
    float vig = 1.0 - dot(v, v) * 0.7;
    float3 o = (bg + c) * vig;
    o += (hash12(i.pos.xy + extra.x * 60.0) - 0.5) / 255.0;
    return float4(o, 1);
}
