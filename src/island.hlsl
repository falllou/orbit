// Draws the island: a signed-distance shape filled with refracted, blurred desktop or a theme.
cbuffer Params : register(b0) {
    float4 box;     // centre xy, half size zw, in pixels
    float2 view;    // view size in pixels
    float radius;
    float scale;    // pixels per DIP
    float fill;     // look::Fill: 0 plain, 1 glass, 2 metal, 3 christmas
    float notch;    // 1 = attached to the top edge
    float time;     // seconds, only moves while the theme is animated
    float rim;      // added along the outline
    float4 top;     // colour, then the part of the tint in the glass or of white in the snow
    float4 bottom;  // colour, then the part of the cover in the ground
};
Texture2D desk : register(t0);
Texture2D cover : register(t1);
SamplerState smp : register(s0);

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

float shape(float2 p) {
    float2 q = abs(p - box.xy) - box.zw + radius;
    float d = min(max(q.x, q.y), 0) + length(max(q, 0)) - radius;
    if (notch > 0.5) {
        // Smooth union with the screen edge: gives the curved shoulders.
        float edge = p.y + 1, k = 14 * scale;
        float h = saturate(0.5 + 0.5 * (edge - d) / k);
        d = lerp(edge, d, h) - k * h * (1 - h);
    }
    return d;
}

float3 glass(float2 p, float d, float2 n) {
    float bend = saturate(1 + d / (16 * scale));
    float2 at = p - n * bend * bend * 22 * scale;
    float3 c = desk.SampleLevel(smp, at / view, 2.5).rgb;
    [unroll] for (int i = 0; i < 8; i++) {
        float a = i * 0.785398;
        c += desk.SampleLevel(smp, (at + float2(cos(a), sin(a)) * 7 * scale) / view, 2.5).rgb;
    }
    c /= 9;
    float grey = dot(c, float3(0.3, 0.59, 0.11));
    c = lerp(grey.xxx, c, 1.35);
    // Dark tint: white text stays readable over a white window.
    c = lerp(saturate(c), top.rgb, top.a);
    float edge = saturate(1 + d / (1.6 * scale));
    return c + edge * (0.10 + 0.28 * abs(dot(n, normalize(float2(-0.5, -1)))));
}

// Always between the two colours: the contrast of the text was checked against them.
float3 metal(float2 p, float d) {
    float2 q = p / scale / 46;
    q += 0.55 * sin(q.yx * 1.7 + time * float2(0.31, 0.43));
    q += 0.35 * sin(q.yx * 3.1 - time * float2(0.27, 0.19));
    // The bands follow the outline near it, as on a drop.
    float band = 3.2 * q.x + 2.1 * q.y + 2.5 * exp(d / (9 * scale));
    return lerp(bottom.rgb, top.rgb, smoothstep(0, 1, 0.5 + 0.5 * sin(band)));
}

float2 random(float2 cell) {
    return frac(sin(float2(dot(cell, float2(127.1, 311.7)), dot(cell, float2(269.5, 183.3)))) * 43758.5);
}

// A night sky, slow snow, and a string of lights along the outline, outside of any text.
float3 christmas(float2 p, float3 sky, float d, float2 n) {
    float snow = 0;
    [unroll] for (int i = 0; i < 2; i++) {
        float size = 17 + 12 * i;
        float2 q = p / scale / size + float2(0.37 * i, -time * (0.32 + 0.1 * i));
        float2 r = random(floor(q) + 17 * i);
        float2 centre = 0.5 + 0.28 * sin(6.28 * r + time * 0.5 * float2(1, 0));
        snow = max(snow, smoothstep(1.7, 0.7, length(frac(q) - centre) * size));
    }
    float3 c = lerp(sky, 1, top.a * snow);
    static const float3 bulbs[4] = {
        float3(1, 0.36, 0.3), float3(1, 0.8, 0.35), float3(0.4, 0.85, 0.5), float3(0.45, 0.7, 1)
    };
    float along = (abs(n.x) > abs(n.y) ? p.y : p.x) / scale / 15;
    float far = length(float2((frac(along) - 0.5) * 15, d / scale + 3.2));
    c += bulbs[(uint)(int)floor(along) & 3] * 0.22 * exp(-far * far / 9);
    return lerp(c, bulbs[(uint)(int)floor(along) & 3], smoothstep(1.9, 1.1, far));
}

float4 ps(float4 pos : SV_Position) : SV_Target {
    float2 p = pos.xy;
    float d = shape(p);
    float alpha = saturate(0.5 - d);
    if (alpha <= 0) return 0;

    float3 c = lerp(top.rgb, bottom.rgb, saturate(p.y / max(box.y + box.w, 1)));
    if (fill > 0.5) {
        float2 grad = float2(shape(p + float2(1, 0)) - shape(p - float2(1, 0)),
                             shape(p + float2(0, 1)) - shape(p - float2(0, 1)));
        float2 n = grad / max(length(grad), 1e-4);
        if (fill < 1.5) c = glass(p, d, n);
        else if (fill < 2.5) c = metal(p, d);
        else c = christmas(p, c, d, n);
    }
    if (bottom.a > 0) {
        // The middle of the cover, faded near the icons and the bottom edge.
        float2 at = (p - box.xy) / (2 * box.z) + 0.5;
        float y = saturate(p.y / (box.y + box.w));
        float part = lerp(0.3, 1, smoothstep(0, 0.4, y)) * lerp(1, 0.3, smoothstep(0.45, 1, y));
        c = lerp(c, cover.SampleLevel(smp, at, 0).rgb, bottom.a * part);
    }
    c += rim * saturate(1 + d / (1.3 * scale));
    return float4(saturate(c) * alpha, alpha);
}
