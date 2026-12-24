// Things worn on the head. They are drawn into their own picture (four samples per pixel, with
// depth), the head itself only hides what is behind it; then the picture is laid on the card
// together with the soft shadow it throws on the face.
cbuffer View : register(b0) {
  float4 turn;     // unit quaternion x, y, z, w
  float4 place;    // middle of the head (px), px per cm, distance of the eye (cm)
  float4 frame;    // surface size (px), strength of the costume, unused
  float4 ambient;  // light from everywhere
  float4 key;      // light from one side
  float4 from;     // direction to it
};
cbuffer Thing : register(b1) {
  float4 at;       // place (cm), scale of the packed coordinates (cm)
  float4 tilt;     // sine, cosine, opacity, sheen
  float4 colour;   // linear rgb, roughness
  float4 surface;  // metal, coat, unused
};
struct VSI { float4 pos : POSITION; float4 normal : NORMAL; };
struct VSO { float4 pos : SV_Position; float3 n : NORMAL; float3 p : TEXCOORD0; };

float3 rotate(float3 v) { return v + 2.0 * cross(turn.xyz, cross(turn.xyz, v) + turn.w * v); }
float3 lean(float3 v) { return float3(v.x, v.y * tilt.y + v.z * tilt.x, v.z * tilt.y - v.y * tilt.x); }

VSO vs(VSI i) {
  VSO o;
  float3 p = rotate(lean(i.pos.xyz * at.w) + at.xyz);
  // A little perspective: what is nearer is larger.
  float near = place.w / (place.w - p.z);
  float2 px = place.xy + float2(p.x, -p.y) * place.z * near;
  o.pos = float4(px / frame.xy * float2(2, -2) + float2(-1, 1), saturate(0.5 - p.z / 120.0), 1);
  o.n = rotate(lean(i.normal.xyz));
  o.p = p;
  return o;
}

// A small photo studio around the head: a large soft light, a strip light and a bright floor.
float3 studio(float3 r, float rough) {
  float w = lerp(0.02, 0.55, rough);
  float3 main = normalize(from.xyz + float3(0, 0.35, 0));
  float soft = smoothstep(0.80 - w, 0.86 + w, dot(r, main));
  float strip = smoothstep(0.90 - w, 0.95 + w, dot(normalize(r.xz + 1e-4), normalize(float2(-main.x * 2.2, 0.35)))) * smoothstep(0.75, 0.2, abs(r.y));
  float sky = 0.42 + 0.42 * smoothstep(-0.3, 1.0, r.y) + 0.18 * smoothstep(-0.2, -0.9, r.y);
  return ambient.rgb * sky + key.rgb * (soft * lerp(1.5, 0.45, rough) + strip * lerp(0.7, 0.2, rough));
}
float ggx(float nh, float a) { float a2 = a * a; float d = nh * nh * (a2 - 1) + 1; return a2 / (3.14159 * d * d); }
float3 encode(float3 c) {
  c = saturate(c);
  return c < 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

float4 ps(VSO i, bool front : SV_IsFrontFace) : SV_Target {
  float3 n = normalize(i.n);
  float3 v = normalize(float3(0, 0, place.w) - i.p);
  if (dot(n, v) < 0) n = normalize(n - 1.05 * dot(n, v) * v);
  float3 l = from.xyz, h = normalize(l + v), r = reflect(-v, n);
  float nl = dot(n, l), nv = saturate(dot(n, v)), nh = saturate(dot(n, h)), vh = saturate(dot(v, h));
  float rough = max(colour.a, 0.05), metal = surface.x, coat = surface.y;
  // Light that wraps around a little, as it does in a room.
  float wrap = saturate((nl + 0.35) / 1.35);
  float3 sky = ambient.rgb * lerp(0.62, 1.1, n.y * 0.5 + 0.5);
  float3 body = colour.rgb * (1 - metal) * (sky + key.rgb * wrap * wrap * 0.9);
  float edge = pow(1 - nv, 5);
  float3 f0 = lerp(0.04, colour.rgb, metal);
  float3 f = f0 + (max(1 - rough, f0) - f0) * edge;
  float shine = ggx(nh, rough * rough) * 0.25 * saturate(nl);
  float3 spec = f * studio(r, rough) + (f0 + (1 - f0) * pow(1 - vh, 5)) * key.rgb * min(shine, 6.0);
  float3 c = body + spec;
  if (coat > 0) {
    float fc = coat * (0.04 + 0.96 * edge);
    c = c * (1 - fc) + fc * studio(r, 0.12) + coat * 0.04 * key.rgb * min(ggx(nh, 0.03) * 0.25 * saturate(nl), 30.0);
  }
  c += tilt.w * pow(1 - nv, 2.5) * lerp(colour.rgb, 1, 0.55) * (sky + key.rgb * wrap * 0.6);
  // Glass: its own colour is thin, its reflections are not.
  float a = tilt.z < 1 ? saturate(tilt.z + edge * 0.5 + max(spec.r, max(spec.g, spec.b)) * 0.5) : 1;
  return float4(encode(c) * a, a);
}
float4 ps_head(VSO i) : SV_Target { return 1; }

Texture2D worn : register(t0);
Texture2D head : register(t1);
SamplerState smp : register(s0);
struct Full { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
Full vs_full(uint id : SV_VertexID) {
  Full o;
  o.uv = float2(id & 1, id >> 1);
  o.pos = float4(o.uv * float2(2, -2) + float2(-1, 1), 0, 1);
  return o;
}
float4 ps_full(Full i) : SV_Target {
  float4 c = worn.SampleLevel(smp, i.uv, 0);
  // The shadow falls away from the light, softer and weaker with the distance.
  float cm = place.z;
  float2 away = float2(-from.x, from.y) * 0.55 + float2(0, 0.25);
  float s = 0, w = 0;
  [unroll] for (int k = 0; k < 16; k++) {
    float a = k * 2.39996, d = sqrt((k + 0.5) / 16.0);
    float2 o = (float2(cos(a), sin(a)) * d * 0.85 - away * (0.4 + d)) * cm / frame.xy;
    float g = 1.2 - d;
    s += worn.SampleLevel(smp, i.uv + o, 0).a * g;
    w += g;
  }
  float shade = s / w * head.SampleLevel(smp, i.uv, 0).r * 0.42;
  return float4(c.rgb, c.a + (1 - c.a) * shade) * frame.z;
}
