// Draws the wallpapers that are not videos: one function each, over the whole screen.
cbuffer Params : register(b0) {
    float2 size;    // of the screen, in pixels
    float time;     // seconds at normal speed
    float sound;    // how loud the PC plays, 0 to 1
    float3 colour;
    float saturation;
    float2 mouse;   // like `p` below
    float brightness;
    float scene;    // its place in `Scene::ALL`
};

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}

// The same number from 0 to 1 for the same cell.
float dice(float2 cell) {
    float3 q = frac(cell.xyx * float3(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return frac((q.x + q.y) * q.z);
}

// 1 on the pointer, 0 far from it.
float near(float2 p, float reach) {
    float2 d = (p - mouse) / reach;
    return exp(-dot(d, d));
}

float3 rain(float2 p) {
    float3 c = colour * (0.05 + 0.13 * (p.y + 0.5));
    c += colour * 0.10 * near(p, 0.35);
    for (int i = 0; i < 4; i++) {
        float far = float(i) / 3.0;
        // The drops go around the pointer, and all lean the same way.
        float2 q = p;
        q.x += q.y * 0.10 - (p.x - mouse.x) * 0.55 * near(p, 0.13);
        q.x = q.x * lerp(26.0, 80.0, far) + float(i) * 17.3;
        float column = floor(q.x);
        float luck = dice(float2(column, float(i)));
        float fall = q.y * lerp(0.9, 2.2, far) - time * lerp(1.5, 0.9, far) * (0.8 + 0.4 * luck) + luck * 57.0;
        float drop = dice(float2(column, floor(fall) + 300.0 * float(i)));
        float tail = frac(fall) - (0.55 - 0.15 * sound);
        // From the end of the tail to the head of the drop.
        float body = saturate(tail / 0.42) * step(tail, 0.42);
        float side = abs(frac(q.x) - 0.5) * 2.0;
        float shape = saturate(1.0 - side / lerp(0.10, 0.28, far));
        float light = lerp(0.75, 0.22, far) * (0.6 + 0.9 * sound);
        c += lerp(colour, float3(1, 1, 1), 0.45) * body * body * shape * light * step(0.45, drop);
    }
    return c;
}

float3 waves(float2 p) {
    float3 c = lerp(colour * 0.10, colour * 0.42, saturate(p.y + 0.55));
    // Thinner than a pixel, the crest would flicker.
    float pixel = 1.0 / size.y;
    for (int i = 0; i < 5; i++) {
        float n = float(i);
        float high = 0.030 + 0.012 * n + 0.045 * sound;
        float x = p.x * (2.6 - 0.28 * n) + n * 1.9;
        float top = -0.12 + 0.125 * n;
        top += high * (sin(x * 1.7 + time * (0.35 + 0.07 * n)) + 0.5 * sin(x * 3.9 - time * (0.52 + 0.05 * n)));
        float d = (p.x - mouse.x) / 0.16;
        top -= 0.07 * exp(-d * d) * exp(-abs(mouse.y - top) * 5.0);
        float under = p.y - top;
        float3 water = colour * lerp(0.62, 0.12, n / 4.0) * (1.0 - 0.5 * saturate(under * 2.5));
        water += lerp(colour, float3(1, 1, 1), 0.5) * 0.35 * exp(-max(under, 0.0) * 90.0) * (0.6 + 0.8 * sound);
        c = lerp(c, water, saturate(under / pixel + 0.5));
    }
    return c;
}

float3 particles(float2 p) {
    float cloud = sin(p.x * 2.3 + time * 0.05 + sin(p.y * 3.1 - time * 0.04)) * sin(p.y * 2.7 - time * 0.03 + p.x);
    float3 c = colour * (0.07 + 0.05 * cloud) + colour * 0.16 * near(p, 0.30);
    for (int i = 0; i < 4; i++) {
        float n = float(i);
        // The near ones move more, and all make room for the pointer.
        float2 q = p - (p - mouse) * 0.45 * near(p, 0.17);
        q = q * (5.0 + 4.0 * n) + float2(n * 7.7, time * (0.16 - 0.025 * n));
        q.x += 0.25 * sin(time * 0.13 + n * 2.0);
        float2 cell = floor(q);
        float luck = dice(cell + n * 31.0);
        float2 centre = 0.5 + 0.22 * float2(sin(time * 0.4 + luck * 40.0), cos(time * 0.33 + luck * 71.0));
        float d = length(frac(q) - centre);
        float r = (0.035 + 0.055 * luck) * (1.0 + 0.9 * sound);
        float blink = 0.55 + 0.45 * sin(time * (0.5 + luck) + luck * 90.0);
        // Gone before the edge of the cell, which would cut it.
        float glow = saturate(1.0 - d / 0.27);
        float light = 0.9 * smoothstep(r, r * 0.45, d) + 0.30 * glow * glow * glow;
        c += lerp(colour, float3(1, 1, 1), 0.35 * luck + 0.2) * light * blink * (1.0 - 0.17 * n) * step(0.35, luck);
    }
    return c;
}

float4 ps(float4 at : SV_Position) : SV_Target {
    float2 p = (at.xy - size * 0.5) / size.y;
    float3 c;
    if (scene < 0.5) c = rain(p);
    else if (scene < 1.5) c = waves(p);
    else c = particles(p);
    float grey = dot(c, float3(0.2126, 0.7152, 0.0722));
    c = max(lerp(float3(grey, grey, grey), c, saturation) * brightness, 0.0);
    // Hides the bands of the dark gradients.
    c += (dice(at.xy) - 0.5) / 255.0;
    return float4(c, 1);
}
