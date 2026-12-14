// Card pixel shader: crop of the shared capture texture + shape mask (SDF) + border + state overlay.
cbuffer CB : register(b0) {
  float4 crop;     // uv rect x0,y0,x1,y1 in the source texture
  float2 size;     // card size in px
  float shape;     // 0 rounded rect, 1 circle, 2 oval, 3 heart
  float border;    // px
  float4 bcolor;   // straight rgba
  float radius;    // px, shape 0
  float mode;      // 0 live, 1 paused, 2 lost, 3 no frame yet
  float2 pad;
};
Texture2D tex : register(t0);
SamplerState smp : register(s0);
struct VSO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VSO vs(uint id : SV_VertexID) {
  VSO o; float2 p = float2((id << 1) & 2, id & 2);
  o.uv = p; o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1); return o;
}
float dot2(float2 v) { return dot(v, v); }
float sdHeart(float2 p) {
  p.x = abs(p.x);
  if (p.y + p.x > 1.0) return sqrt(dot2(p - float2(0.25, 0.75))) - sqrt(2.0) / 4.0;
  return sqrt(min(dot2(p - float2(0.0, 1.0)), dot2(p - 0.5 * max(p.x + p.y, 0.0)))) * sign(p.x - p.y);
}
float sdRound(float2 p, float2 b, float r) {
  float2 q = abs(p) - b + r;
  return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}
float sdEllipse(float2 p, float2 r) {
  float k0 = length(p / r);
  float k1 = length(p / (r * r));
  return k1 > 0.0 ? k0 * (k0 - 1.0) / k1 : -min(r.x, r.y);
}
float sdBox(float2 p, float2 b) { float2 q = abs(p) - b; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0); }
float4 ps(VSO i) : SV_Target {
  float2 p = (i.uv - 0.5) * size;
  float d;
  if (shape < 0.5) d = sdRound(p, size * 0.5, min(radius, min(size.x, size.y) * 0.5));
  else if (shape < 1.5) d = length(p) - min(size.x, size.y) * 0.5;
  else if (shape < 2.5) d = sdEllipse(p, size * 0.5);
  else {
    float s = min(size.x, size.y) * 0.5 / 0.62;
    float2 q = float2(p.x, -p.y) / s + float2(0.0, 0.6);
    d = sdHeart(q) * s;
  }
  float a = saturate(0.5 - d);
  float2 uv = lerp(crop.xy, crop.zw, i.uv);
  float3 c = tex.SampleLevel(smp, uv, 0).rgb;
  float m = min(size.x, size.y);
  if (mode > 2.5) {
    c = float3(0.10, 0.10, 0.12);
  } else if (mode > 1.5) {
    // lost: dark card with a cross
    float2 q = p / m;
    float cross = min(abs(q.x - q.y), abs(q.x + q.y)) * 0.7071;
    float on = saturate((0.025 - cross) * m) * step(max(abs(q.x), abs(q.y)), 0.18);
    c = lerp(float3(0.10, 0.10, 0.12), float3(0.85, 0.30, 0.30), on);
  } else if (mode > 0.5) {
    // paused: dimmed, desaturated frame + pause bars
    float g = dot(c, float3(0.299, 0.587, 0.114));
    c = lerp(c, g.xxx, 0.6) * 0.35;
    float2 q = p / m;
    float bars = min(sdBox(q - float2(-0.07, 0), float2(0.035, 0.12)), sdBox(q - float2(0.07, 0), float2(0.035, 0.12)));
    c = lerp(c, float3(0.95, 0.95, 0.95), saturate(0.5 - bars * m));
  }
  float bm = border > 0.0 ? saturate(d + border + 0.5) * bcolor.a : 0.0;
  c = lerp(c, bcolor.rgb, bm);
  return float4(c * a, a);
}
