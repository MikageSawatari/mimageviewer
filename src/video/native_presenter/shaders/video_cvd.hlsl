// Display-only transform, after grade/resampling. BGRA8_UNORM stores sRGB bytes.
// The video swap chain uses DXGI_ALPHA_MODE_IGNORE: RGB is opaque, regardless
// of the source alpha byte. Premultiplied-alpha processing belongs to egui only.
Texture2D<float4> Source : register(t0);
cbuffer Transform : register(b0) {
    float4 M10; float4 M11; float4 M12;
    float4 M20; float4 M21; float4 M22;
    float4 Normal;
};
float4 vs_main(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
}
float3 decode_srgb(float3 v) {
    return float3(v.r <= 0.04045 ? v.r / 12.92 : pow((v.r + 0.055) / 1.055, 2.4),
                  v.g <= 0.04045 ? v.g / 12.92 : pow((v.g + 0.055) / 1.055, 2.4),
                  v.b <= 0.04045 ? v.b / 12.92 : pow((v.b + 0.055) / 1.055, 2.4));
}
float3 encode_srgb(float3 v) {
    return float3(v.r <= 0.0031308 ? 12.92 * v.r : 1.055 * pow(v.r, 1.0 / 2.4) - 0.055,
                  v.g <= 0.0031308 ? 12.92 * v.g : 1.055 * pow(v.g, 1.0 / 2.4) - 0.055,
                  v.b <= 0.0031308 ? 12.92 * v.b : 1.055 * pow(v.b, 1.0 / 2.4) - 0.055);
}
float4 ps_main(float4 position : SV_Position) : SV_Target {
    float4 p = Source.Load(int3(int2(position.xy), 0));
    float3 rgb = decode_srgb(p.rgb);
    float3 result = dot(rgb, Normal.xyz) >= 0
        ? float3(dot(rgb, M10.xyz), dot(rgb, M11.xyz), dot(rgb, M12.xyz))
        : float3(dot(rgb, M20.xyz), dot(rgb, M21.xyz), dot(rgb, M22.xyz));
    return float4(encode_srgb(saturate(result)), 1.0);
}
