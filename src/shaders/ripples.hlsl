// Ripple water: height-field wave simulation (r = height, g = previous height) shown as
// refracted pool floor with animated caustics, curvature focusing and specular glints.

cbuffer P : register(b0)
{
    float2 texel;    // 1 / sim size
    float damping;
    float strength;  // drop height
    float2 center;   // drop centre (uv)
    float radius;    // drop radius (height units)
    float aspect;
    float2 screen;
    float time;
    float scale;
};

Texture2D<float4> tA : register(t0);

float4 ps_drop(VOut i) : SV_Target
{
    float4 c = tA.Load(int3(int2(i.pos.xy), 0));
    float2 d = i.uv - center;
    d.x *= aspect;
    float r = length(d) / radius;
    float bump = r < 1.0 ? 0.5 + 0.5 * cos(r * 3.14159) : 0.0;
    c.r += bump * strength;
    return c;
}

float4 ps_step(VOut i) : SV_Target
{
    int2 q = int2(i.pos.xy);
    int2 hi = int2(round(1.0 / texel)) - 1;
    float4 C = tA.Load(int3(q, 0));
    float L = tA.Load(int3(clamp(q - int2(1, 0), 0, hi), 0)).r;
    float R = tA.Load(int3(clamp(q + int2(1, 0), 0, hi), 0)).r;
    float T = tA.Load(int3(clamp(q - int2(0, 1), 0, hi), 0)).r;
    float B = tA.Load(int3(clamp(q + int2(0, 1), 0, hi), 0)).r;
    float n = ((L + R + T + B) * 0.5 - C.g) * damping;
    return float4(n, C.r, 0, 1);
}

float H(float2 uv) { return tA.SampleLevel(samp, uv, 0).r; }

float4 ps_display(VOut i) : SV_Target
{
    float2 uv = i.uv;
    float h = H(uv);
    float hl = H(uv - float2(texel.x, 0)), hr = H(uv + float2(texel.x, 0));
    float ht = H(uv - float2(0, texel.y)), hb = H(uv + float2(0, texel.y));
    float3 n = normalize(float3(-(hr - hl) * 5.0, -(hb - ht) * 5.0, 1.0));
    float lap = hl + hr + ht + hb - 4.0 * h;

    float2 ruv = uv + n.xy * 0.035;
    float2 fp = float2(ruv.x * aspect, ruv.y);
    float3 floorCol = lerp(float3(0.00, 0.16, 0.22), float3(0.02, 0.06, 0.26), saturate(ruv.y));
    floorCol = lerp(floorCol, float3(0.18, 0.02, 0.22), saturate(ruv.x * 0.8 - ruv.y * 0.3));

    // Animated caustics.
    float2 cp = fp * 7.0;
    float c1 = sin(cp.x + time * 0.6 + sin(cp.y * 0.8 + time * 0.4) * 1.5);
    float c2 = sin(cp.y * 1.1 - time * 0.5 + sin(cp.x * 0.9 - time * 0.3) * 1.5);
    float c3 = sin((cp.x + cp.y) * 0.7 + time * 0.45);
    float caust = pow(saturate(1.0 - abs(c1 + c2 + c3) / 1.6), 6.0);
    floorCol += TEAL * caust * 0.08;

    // Ripples focus light (concave) or spread it (convex).
    floorCol *= 1.0 + saturate(-lap * 30.0) * 1.6 - saturate(lap * 30.0) * 0.4;

    float3 L = normalize(float3(-0.35, -0.55, 0.75));
    float spec = pow(saturate(dot(reflect(-L, n), float3(0, 0, 1))), 120.0);
    float fres = pow(1.0 - n.z, 2.0);
    float3 col = floorCol + spec * 0.9 + lerp(TEAL, BLUE, 0.5) * fres * 3.0;

    float2 v = uv - 0.5;
    col *= 1.0 - dot(v, v) * 0.6;
    col = 1.0 - exp(-col * 1.6);
    col += (hash12(i.pos.xy + time * 60.0) - 0.5) / 255.0;
    return float4(col, 1);
}
