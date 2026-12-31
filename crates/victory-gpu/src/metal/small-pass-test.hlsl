// Test programs for the kernel that stands in for short passes (VICTORY_METAL_SMALL_PASSES; src/metal/tests.rs,
// a_small_pass_as_a_kernel_gives_the_passs_picture): one triangle over the whole target, its coordinate 0 to 1 over
// the target, and a weighted sum of pairs of samples either side of it along x or y, all resources from the heap.
// Built with no root signature: the test gives each stage its own.
cbuffer UserData : register(b0, space0) { uint4 ud; };  // the slots of the weights, texture and constants; 0 x, 1 y

struct V { float4 position : SV_Position; float2 uv : TEXCOORD0; };

V vs_main(uint id : SV_VertexID)
{
    V v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.position = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

float4 ps_main(V v) : SV_Target0
{
    ByteAddressBuffer weights = ResourceDescriptorHeap[ud.x];
    Texture2D<float4> from = ResourceDescriptorHeap[ud.y];
    ByteAddressBuffer constants = ResourceDescriptorHeap[ud.z];
    SamplerState s = SamplerDescriptorHeap[0];
    float2 way = ud.w == 0 ? float2(asfloat(constants.Load(0)), 0) : float2(0, asfloat(constants.Load(4)));
    int pairs = min((int)constants.Load(8), 97);
    float level = asfloat(constants.Load(120));
    float3 sum = 0;
    for (int i = 0; i < pairs; i++)
    {
        float2 pair = asfloat(weights.Load2(8 * i));
        float3 both = from.SampleLevel(s, mad(way, -pair.x, v.uv), level).rgb + from.SampleLevel(s, mad(way, pair.x, v.uv), level).rgb;
        sum = mad(pair.y, both, sum);
    }
    return float4(sum, 1);
}

// The bloom's step down (VICTORY_METAL_SMALL_PASSES_DOWN; src/metal/tests.rs, a_step_down_as_a_kernel_gives_the_passs_picture), written
// as the title's program works: 13 samples weighted by their brightness, in five boxes of four.
Texture2D<float4> down_from() { return ResourceDescriptorHeap[ud.y]; }
struct Taken { float3 v[13]; float w[13]; };
float3 box(Taken t, int a, int b, int c, int d)
{
    float3 sum = mad(t.w[d], t.v[d], mad(t.w[c], t.v[c], mad(t.w[b], t.v[b], t.v[a] * t.w[a])));
    return sum * (1.0 / (((t.w[a] + t.w[b]) + t.w[c]) + t.w[d]));
}
float3 kept(float3 v) { return select((asuint(v) & 0x7f800000) == 0x7f800000, float3(0, 0, 0), clamp(v, 0, 65535)); }

float4 ps_down(V v) : SV_Target0
{
    static const float2 at[13] = { {0, 0}, {-.5, -.5}, {-.5, .5}, {.5, -.5}, {.5, .5}, {-1, -1}, {0, -1}, {1, -1}, {-1, 0}, {1, 0}, {-1, 1}, {0, 1}, {1, 1} };
    ByteAddressBuffer constants = ResourceDescriptorHeap[ud.z];
    SamplerState s = SamplerDescriptorHeap[0];
    float4 colour = asfloat(constants.Load4(0)), more = asfloat(constants.Load4(16));
    Taken t;
    for (int i = 0; i < 13; i++)
    {
        t.v[i] = down_from().Sample(s, mad(at[i], more.xy + more.xy, v.uv)).rgb;
        t.w[i] = 1.0 / mad(more.w, mad(0.0720999985933303833, t.v[i].z, mad(0.212500005960464478, t.v[i].x, 0.715399980545043945 * t.v[i].y)), 1.0);
    }
    float3 outer = box(t, 6, 5, 8, 0) + box(t, 6, 7, 0, 9) + box(t, 0, 8, 10, 11) + box(t, 0, 9, 11, 12);
    return float4(kept(colour.rgb * mad(0.125, outer, box(t, 1, 2, 3, 4) * 0.5)), kept(colour.aaa).x);
}
