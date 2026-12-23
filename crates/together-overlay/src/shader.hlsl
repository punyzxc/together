// Card shaders. Three kinds of quads in one pipeline, premultiplied blending:
// 0 = drop shadow outside the shape, 1 = video (crop of the shared capture texture, shape mask,
// border, state overlay), 2 = decor sprite.
cbuffer CB : register(b0) {
  float4 crop;    // uv rect x0,y0,x1,y1 in the source texture
  float4 frame;   // surface size (px), video centre in the surface (px)
  float4 vshape;  // video size (px), shape (0 rounded, 1 circle, 2 oval, 3 heart), radius (px)
  float4 bcolor;  // straight rgba
  float4 params;  // border (px), mode (0 live, 1 paused, 2 lost, 3 no frame), opacity, kind
  float4 quad;    // quad centre in the surface (px), half x axis (px)
  float4 quad2;   // half y axis (px), clip to shape, layer alpha
  float4 extra;   // shadow softness (px), shadow offset y (px), shadow alpha, hairline (px)
};
Texture2D tex : register(t0);
SamplerState smp : register(s0);
struct VSO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VSO vs(uint id : SV_VertexID) {
  VSO o;
  float2 c = float2(id & 1, id >> 1);
  float2 s = c * 2.0 - 1.0;
  float2 px = quad.xy + s.x * quad.zw + s.y * quad2.xy;
  o.uv = c;
  o.pos = float4(px / frame.xy * float2(2, -2) + float2(-1, 1), 0, 1);
  return o;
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
// Signed distance to the card outline, p relative to the video centre.
float sdCard(float2 p) {
  float2 size = vshape.xy;
  if (vshape.z < 0.5) return sdRound(p, size * 0.5, min(vshape.w, min(size.x, size.y) * 0.5));
  if (vshape.z < 1.5) return length(p) - min(size.x, size.y) * 0.5;
  if (vshape.z < 2.5) return sdEllipse(p, size * 0.5);
  float s = min(size.x, size.y) * 0.5 / 0.62;
  return sdHeart(float2(p.x, -p.y) / s + float2(0.0, 0.6)) * s;
}
// The video crop at `uv`. A card is usually much smaller than the camera tile, so one bilinear
// tap would skip source pixels (jagged, shimmering edges): average up to 4 x 4 taps per pixel.
float3 video(float2 uv) {
  float2 ts;
  tex.GetDimensions(ts.x, ts.y);
  float2 span = (crop.zw - crop.xy) / vshape.xy;
  int2 n = (int2)clamp(ceil(span * ts - 0.01), 1.0, 4.0);
  float2 at = lerp(crop.xy, crop.zw, uv);
  float2 lo = crop.xy + 0.5 / ts, hi = max(lo, crop.zw - 0.5 / ts);
  float3 sum = 0;
  [loop] for (int y = 0; y < n.y; y++) {
    [loop] for (int x = 0; x < n.x; x++) {
      float2 o = (float2(x, y) + 0.5) / n - 0.5;
      sum += tex.SampleLevel(smp, clamp(at + o * span, lo, hi), 0).rgb;
    }
  }
  return sum / (n.x * n.y);
}
float4 ps(VSO i) : SV_Target {
  float2 dx = ddx(i.uv), dy = ddy(i.uv);
  float2 p = i.pos.xy - frame.zw;
  float d = sdCard(p);
  float a = saturate(0.5 - d);
  float opacity = params.z;
  if (params.w < 0.5) {
    float soft = max(extra.x, 0.001);
    float s = 1.0 - smoothstep(-soft, soft, sdCard(p - float2(0.0, extra.y)));
    return float4(0, 0, 0, s * extra.z * (1.0 - a) * opacity);
  }
  if (params.w > 1.5) {
    float4 t = tex.SampleGrad(smp, i.uv, dx, dy);
    return t * (quad2.w * opacity * (quad2.z > 0.5 ? a : 1.0));
  }
  float2 size = vshape.xy;
  float3 c = video(i.uv);
  float m = min(size.x, size.y);
  float mode = params.y;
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
  float border = params.x;
  if (border > 0.0) {
    c = lerp(c, bcolor.rgb, saturate(d + border + 0.5) * bcolor.a);
  } else {
    c = lerp(c, float3(1, 1, 1), saturate(d + extra.w + 0.5) * 0.22);
  }
  a *= opacity;
  return float4(c * a, a);
}
