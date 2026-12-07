Texture2D<float4> InputColor : register(t0);
RWTexture2D<float4> OutputColor : register(u0);

cbuffer Settings : register(b0) {
    uint2 Extent;
    float Exposure;
    uint Resolve;
};

// ACES filmic curve approximation (Krzysztof Narkowicz, 2016), the same
// curve NVIDIA RTX Remix uses. Gamma-encode this display-range signal for NR.
float3 tone_map(float3 x) {
    return saturate((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14));
}

[numthreads(8, 8, 1)]
void main(uint2 pixel : SV_DispatchThreadID) {
    if (any(pixel >= Extent)) return;
    float4 inputValue = InputColor.Load(int3(pixel, 0));
    if (Resolve == 0) {
        float3 hdr = all(isfinite(inputValue.rgb)) ? clamp(inputValue.rgb, 0.0, 65504.0) : 0.0;
        OutputColor[pixel] = float4(pow(tone_map(hdr * Exposure), 1.0 / 2.2), 1.0);
        return;
    }
    float4 original = OutputColor[pixel];
    if (!all(isfinite(inputValue.rgb)) || !all(isfinite(original.rgb))) return;
    float3 hdr = clamp(original.rgb, 0.0, 65504.0);
    float3 tone = tone_map(hdr * Exposure);
    float3 neural = pow(saturate(inputValue.rgb), 2.2);
    // Re-anchor the model's relative gain to the original HDR. Limiting gain
    // near black avoids amplifying quantization. Retain clipped highlights.
    float3 gain = clamp((neural + 0.001) / (tone + 0.001), 0.0, 4.0);
    float3 restored = min(hdr * lerp(gain, 1.0, smoothstep(0.85, 1.0, tone)), 65504.0);
    OutputColor[pixel] = float4(restored + min(original.rgb, 0.0), original.a);
}
