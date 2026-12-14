// Audio waves: five glowing ribbons whose amplitude follows the system audio spectrum
// (bass in the centre, treble at the edges), a bass glow from below, the cursor bends the
// ribbons, and a click sends out a pulse ring.

cbuffer P : register(b0)
{
    float2 screen;
    float time;
    float scale;
    float2 cursor;
    float cursorOn;
    float bass;
    float2 click;
    float clickAge;
    float level;
    float4 bands[16];
};

float bandAt(int i)
{
    i = clamp(i, 0, 63);
    return bands[i >> 2][i & 3];
}

float spectrum(float x)
{
    float f = saturate(x) * 62.0;
    int i = (int)f;
    return lerp(bandAt(i), bandAt(i + 1), frac(f));
}

float4 ps_audio(VOut i) : SV_Target
{
    float aspect = screen.x / screen.y;
    float2 uv = i.uv;
    float2 p = float2(uv.x * aspect, uv.y);
    float3 col = lerp(float3(0.012, 0.010, 0.040), float3(0.020, 0.008, 0.050), uv.y);

    // Bass glow from the bottom centre.
    float2 g = float2((uv.x - 0.5) * aspect, 1.0 - uv.y);
    col += lerp(INDIGO, MAGENTA, bass) * (0.10 + 0.55 * bass) * exp(-length(g) * 2.2);

    float2 c = cursor / screen.y;
    const float3 palette[5] = { TEAL, BLUE, float3(0.45, 0.12, 1.0), MAGENTA, float3(0.2, 0.75, 0.75) };

    [unroll]
    for (int k = 0; k < 5; k++)
    {
        float fk = k;
        float x = abs(uv.x - 0.5) * 2.0;
        float sx = pow(x, 0.85) * 0.9 + 0.02 * fk;
        float s = (spectrum(sx - 0.06) + 2.0 * spectrum(sx - 0.03) + 3.0 * spectrum(sx) + 2.0 * spectrum(sx + 0.03) + spectrum(sx + 0.06)) / 9.0;
        float base = 0.30 + 0.10 * fk;
        float amp = (0.012 + 0.16 * s) * (1.0 - 0.12 * fk);
        float y = base
            + amp * sin(p.x * (5.0 + 2.3 * fk) + time * (1.1 + 0.35 * fk) + fk * 1.7)
            + amp * 0.5 * sin(p.x * (11.0 + 3.1 * fk) - time * (1.7 + 0.2 * fk));
        if (cursorOn > 0.5)
        {
            float2 d = p - c;
            float bend = exp(-dot(d, d) / 0.015);
            y += (base < c.y ? -1.0 : 1.0) * bend * 0.06;
        }
        float dist = abs(uv.y - y) * screen.y;
        float w = (1.0 + 2.5 * s) * scale;
        float glow = exp(-dist / w) + 0.35 * exp(-dist / (w * 10.0));
        col += palette[k] * glow * (0.35 + 1.3 * s);
    }

    if (clickAge < 1.5)
    {
        float r = length(p - click / screen.y);
        float ring = clickAge * 0.9;
        float fade = 1.0 - clickAge / 1.5;
        col += lerp(TEAL, MAGENTA, 1.0 - fade) * exp(-abs(r - ring) * 60.0) * fade * 1.5;
    }

    col = 1.0 - exp(-col * 1.3);
    float2 v = uv - 0.5;
    col *= 1.0 - dot(v, v) * 0.6;
    col += (hash12(i.pos.xy + time * 60.0) - 0.5) / 255.0;
    return float4(col, 1);
}
