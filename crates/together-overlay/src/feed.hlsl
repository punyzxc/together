// The picture for other programs: the video, and later the finished picture as I420.
cbuffer C : register(b0) { float4 crop; float2 size; float2 spare; };
Texture2D tex : register(t0);
SamplerState smp : register(s0);

struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

V vs(uint id : SV_VertexID) {
  V o;
  o.uv = float2((id << 1) & 2, id & 2);
  o.pos = float4(o.uv * float2(2, -2) + float2(-1, 1), 0, 1);
  return o;
}

float4 video(V i) : SV_Target {
  return float4(tex.SampleLevel(smp, lerp(crop.xy, crop.zw, i.uv), 0).rgb, 1);
}

// Layout of the target, one byte a pixel: `size.y` rows of brightness, then a quarter as many
// bytes of blue and of red, as they follow each other in memory. BT.601, as cameras do.
float i420(V i) : SV_Target {
  uint2 p = uint2(i.pos.xy);
  uint2 s = uint2(size);
  if (p.y < s.y) {
    float3 c = tex.Load(int3(p, 0)).rgb;
    return dot(c, float3(65.481, 128.553, 24.966)) / 255.0 + 16.0 / 255.0;
  }
  uint n = (p.y - s.y) * s.x + p.x;
  uint2 half_size = s / 2;
  uint plane = half_size.x * half_size.y;
  bool red = n >= plane;
  n = red ? n - plane : n;
  uint2 q = uint2(n % half_size.x, n / half_size.x);
  // Between four points: their mean.
  float3 c = tex.SampleLevel(smp, (float2(q) * 2.0 + 1.0) / float2(s), 0).rgb;
  float3 k = red ? float3(112.0, -93.786, -18.214) : float3(-37.797, -74.203, 112.0);
  return dot(c, k) / 255.0 + 128.0 / 255.0;
}
