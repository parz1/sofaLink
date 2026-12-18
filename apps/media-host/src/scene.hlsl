// Fixed 10-second fly-through. Geometry repeats after 40 city blocks.
cbuffer Clock : register(b0) { float seconds; float2 viewport; float padding; };

float4 vertex(uint id : SV_VertexID) : SV_Position {
    float2 pos = float2((id << 1) & 2, id & 2);
    // Clockwise after D3D viewport Y inversion, so the default rasterizer keeps it.
    return float4(pos * float2(2, -2) + float2(-1, 1), 0, 1);
}

float hash(float2 p) {
    float3 a = frac(p.xyx * float3(.1031, .1030, .0973));
    a += dot(a, a.yzx + 33.33);
    return frac((a.x + a.y) * a.z);
}

// Ray / axis-aligned box, including the entry face normal.
float intersect(float3 origin, float3 invDir, float3 extent, out float3 normal) {
    float3 t = -origin * invDir;
    float3 delta = extent * abs(invDir);
    float3 near = t - delta;
    float front = max(max(near.x, near.y), near.z);
    float3 far = t + delta;
    normal = -sign(invDir) * step(front.xxx, near);
    return front > 0 && front < min(min(far.x, far.y), far.z) ? front : 500;
}

float4 pixel(float4 position : SV_Position) : SV_Target {
    float2 uv = (2 * position.xy - viewport) / viewport.y;
    float angle = .62831853 * seconds;
    float3 eye = float3(2.1 * sin(angle), 2.4 + .5 * cos(2 * angle), 32 * seconds);
    float3 ray = normalize(float3(uv.x + .14 * cos(angle), -uv.y + .09, 1.35));
    float3 inv = 1 / ray;
    float3 sun = normalize(float3(-.38, .24, 1));
    float3 haze = float3(.92, .48, .26);
    float3 sky = lerp(haze, float3(.045, .12, .34), saturate(ray.y * 1.9));
    sky += float3(1, .8, .5) * pow(saturate(dot(ray, sun)), 500);
    float3 color = sky;
    float depth = 500;
    if (ray.y < 0) {
        depth = -eye.y / ray.y;
        float3 p = eye + depth * ray;
        float lane = abs(frac(p.x / 3.5) - .5);
        float stripe = (lane < .022 && frac(p.z / 5) > .45) || abs(abs(p.x)-6.6) < .09;
        float shadow = .48 + .52 * step(.21, frac((p.z + p.x * .6) / 8));
        color = lerp(float3(.085,.095,.125), float3(1,.82,.42), stripe) * shadow;
        color += .04 * hash(floor(p.xz * 6));
    }
    // Traverse blocks in depth order. The camera always stays on the boulevard.
    float side = sign(ray.x);
    [loop] for (int i = 0; i < 16; ++i) {
        float block = floor(eye.z / 8) + i;
        if ((block * 8 - eye.z) * inv.z > depth) break;
        float seed = hash(float2(block % 40, side));
        float height = 3 + 18 * seed;
        float3 n;
        float distance = intersect(eye - float3(side * (11 + seed), height, block * 8 + 4),
                                   inv, float3(3.8, height, 3.65), n);
        if (distance < depth) {
            depth = distance;
            float3 p = eye + ray * depth;
            float2 pane = float2(p.x + p.z, p.y) * float2(1.5, .84);
            float light = hash(floor(pane) + seed);
            float glass = all(abs(frac(pane) - .5) < float2(.35, .31));
            float3 wall = lerp(float3(.07,.11,.18), float3(.5,.32,.24), seed);
            color = wall * (.36 + .64 * saturate(dot(n, sun)));
            color += glass * (light > .77 ? float3(1,.61,.19) : float3(.04,.09,.15));
            break;
        }
    }
    [unroll] for (int j = 0; j < 3; ++j) {
        float3 n;
        float z = 9 + j * 13 + 6 * sin(angle * 2 + j);
        float3 local = eye - float3((j-1)*3.5, .69, eye.z + z);
        float distance = intersect(local, inv, float3(1,.69,2), n);
        if (distance < depth) {
            depth = distance;
            float3 q = local + ray * depth;
            color = float3(.06,.25,.36) * (.5 + .5 * n.y);
            if (abs(q.x) > .53 && abs(q.y) < .13) color = float3(1,.04,.01);
        }
    }
    if (depth < 500) color = lerp(color, haze, 1-exp(-.011*depth));
    return float4(sqrt(saturate(color)), 1);
}
