// Time-of-day sky: gradient, sun or crescent moon on an arc, twinkling stars, drifting
// clouds, two hill silhouettes. The cursor parts the clouds and brightens nearby stars;
// a click launches a shooting star.

cbuffer P : register(b0)
{
    float2 screen;
    float time;
    float scale;
    float2 cursor;
    float cursorOn;
    float hour;      // local time, 0..24
    float sunrise;
    float sunset;
    float shootAge;
    float seed;
    float2 shoot;    // shooting star start (p space: x * aspect, y)
    float2 shootDir;
};

float vnoise(float2 p)
{
    float2 i = floor(p), f = frac(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash12(i), b = hash12(i + float2(1, 0));
    float c = hash12(i + float2(0, 1)), d = hash12(i + float2(1, 1));
    return lerp(lerp(a, b, f.x), lerp(c, d, f.x), f.y);
}

float fbm(float2 p)
{
    float s = 0.0, a = 0.5;
    [unroll]
    for (int k = 0; k < 5; k++)
    {
        s += a * vnoise(p);
        p = p * 2.03 + 17.1;
        a *= 0.5;
    }
    return s;
}

float4 ps_sky(VOut i) : SV_Target
{
    float aspect = screen.x / screen.y;
    float2 uv = i.uv;
    float2 p = float2(uv.x * aspect, uv.y);
    float h = uv.y;

    // Sun elevation (-1..1) and progress across its day or night arc (0..1).
    bool isDay = hour >= sunrise && hour <= sunset;
    float dayLen = sunset - sunrise;
    float prog, elev;
    if (isDay)
    {
        prog = (hour - sunrise) / dayLen;
        elev = sin(prog * 3.14159);
    }
    else
    {
        float t = hour > sunset ? hour - sunset : hour + 24.0 - sunset;
        prog = t / (24.0 - dayLen);
        elev = -sin(prog * 3.14159) * 0.8;
    }
    float dayK = smoothstep(-0.05, 0.35, elev);
    float twi = exp(-pow(elev / 0.2, 2.0));
    float nightK = smoothstep(0.02, -0.25, elev);

    float3 top = lerp(float3(0.012, 0.014, 0.060), float3(0.06, 0.28, 0.72), dayK);
    float3 bottom = lerp(float3(0.07, 0.035, 0.19), float3(0.50, 0.78, 0.96), dayK);
    top = lerp(top, float3(0.18, 0.08, 0.38), twi * 0.7);
    bottom = lerp(bottom, float3(1.0, 0.42, 0.30), twi * 0.85);
    float3 col = lerp(top, bottom, pow(saturate(h / 0.8), 1.4));

    // Sun or moon on the arc.
    float2 body = float2((0.08 + 0.84 * prog) * aspect, 0.80 - 0.62 * abs(elev));
    float d = length(p - body);
    if (isDay)
    {
        float3 sunCol = lerp(float3(1.0, 0.45, 0.2), float3(1.0, 0.95, 0.85), dayK);
        col += sunCol * (smoothstep(0.036, 0.030, d) * 2.0 + exp(-d * 9.0) * 0.45 * (0.5 + twi) + exp(-d * 2.5) * 0.15);
    }
    else
    {
        float disk = smoothstep(0.028, 0.024, d);
        float bite = smoothstep(0.026, 0.022, length(p - body - float2(0.013, -0.007)));
        col += float3(0.85, 0.88, 1.0) * disk * (1.0 - bite) * 1.2 + float3(0.5, 0.6, 1.0) * exp(-d * 12.0) * 0.12;
    }

    // Stars.
    if (nightK > 0.0)
    {
        float cell = 26.0 * scale;
        float2 gp = i.pos.xy / cell;
        float2 id = floor(gp);
        float2 f = frac(gp) - 0.5;
        float r = hash12(id + seed);
        if (r > 0.92)
        {
            float2 off = float2(hash12(id + 3.1), hash12(id + 7.7)) - 0.5;
            float sd = length(f - off * 0.7);
            float tw = 0.6 + 0.4 * sin(time * (1.0 + 3.0 * r) + r * 40.0);
            float near = 1.0;
            if (cursorOn > 0.5)
            {
                float2 dc = i.pos.xy - cursor;
                near += 2.5 * exp(-dot(dc, dc) / (160.0 * 160.0 * scale * scale));
            }
            col += float3(0.85, 0.9, 1.0) * smoothstep(0.11, 0.0, sd) * tw * near * nightK * 1.7
                * ((r - 0.92) / 0.08 + 0.3) * (1.0 - smoothstep(0.6, 0.8, h));
        }
    }

    // Clouds.
    float2 cp = float2(p.x * 1.6 + time * 0.012, p.y * 3.2);
    float dens = smoothstep(0.48, 0.85, fbm(cp * 1.4)) * smoothstep(0.85, 0.2, h);
    if (cursorOn > 0.5)
    {
        float2 dc = (i.pos.xy - cursor) / screen.y;
        dens *= 1.0 - 0.75 * exp(-dot(dc, dc) / 0.012);
    }
    float3 cloudCol = lerp(float3(0.06, 0.06, 0.12), float3(0.97, 0.97, 1.0), dayK);
    cloudCol = lerp(cloudCol, float3(1.0, 0.55, 0.45), twi * 0.8);
    col = lerp(col, cloudCol, dens * 0.8);

    // Shooting star.
    if (shootAge < 1.2)
    {
        float2 head = shoot + shootDir * shootAge * 0.9;
        float2 tail = head - shootDir * 0.18;
        float2 pa = p - tail, ba = head - tail;
        float t = saturate(dot(pa, ba) / dot(ba, ba));
        float dl = length(pa - ba * t) * screen.y;
        col += float3(0.9, 0.95, 1.0) * exp(-dl / (1.2 * scale)) * t * t * (1.0 - shootAge / 1.2) * 2.0;
    }

    // Hills.
    float hill1 = 0.72 + 0.14 * fbm(float2(p.x * 2.2, 3.0));
    float hill2 = 0.83 + 0.10 * fbm(float2(p.x * 3.6 + 9.0, 7.0));
    float3 h1c = lerp(float3(0.02, 0.015, 0.06), float3(0.10, 0.12, 0.30), dayK) + float3(0.25, 0.08, 0.10) * twi * 0.3;
    float aa = 1.5 / screen.y;
    col = lerp(col, h1c, smoothstep(hill1, hill1 + aa, h));
    col = lerp(col, h1c * 0.45, smoothstep(hill2, hill2 + aa, h));

    col += (hash12(i.pos.xy + time * 60.0) - 0.5) / 255.0;
    return float4(col, 1);
}
