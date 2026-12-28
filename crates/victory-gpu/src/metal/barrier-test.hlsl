// The order of what pixel programs write (src/metal/tests.rs,
// `passes_keep_the_order_of_the_barrier`): `ps_write` stores a word a pixel
// after `k.z` steps of arithmetic; `ps_read` copies another pixel's word to
// the second half of the buffer, and so does `vs_read` from a vertex, whose
// triangles have no area (`ps_none` goes with it). Built with no root
// signature: the test gives each stage its own.
RWByteAddressBuffer words : register(u0, space0);
cbuffer UserData : register(b0, space0) { uint4 k; }; // side, value, steps

float4 ps_write(float4 position : SV_Position) : SV_Target0
{
    uint at = uint(position.x) + uint(position.y) * k.x;
    uint h = at + k.y;
    for (uint i = 0; i < k.z; i++)
        h = h * 1664525u + 1013904223u;
    words.Store(at * 4, k.y + (h == 0x12345678u ? 1u : 0u));
    return 0;
}

void read(uint at)
{
    uint all = k.x * k.x;
    words.Store((all + at) * 4, words.Load(((at + k.x * 977u + 531u) % all) * 4));
}

float4 ps_read(float4 position : SV_Position) : SV_Target0
{
    read(uint(position.x) + uint(position.y) * k.x);
    return 1;
}

float4 vs_read(uint id : SV_VertexID) : SV_Position
{
    read(id);
    return float4(0, 0, 0, 1);
}

float4 ps_none(float4 position : SV_Position) : SV_Target0
{
    return 1;
}
