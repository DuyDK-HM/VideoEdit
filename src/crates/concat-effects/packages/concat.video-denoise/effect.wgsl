struct Params { strength: f32 }

// Fork: a bilateral filter on the display level. Each neighbour within
// three pixels counts by how near it lies and by how close its colour is,
// so the speckle of a low-light sensor - small differences on a flat wall,
// on skin - averages away, while an edge - a big difference - is left as it
// was. `strength` widens what counts as "close": at 0 only an identical
// colour does, and the picture comes through untouched. A level past white
// is carried, never clipped; alpha is the pixel's own.
fn effect(uv: vec2<f32>) -> vec4<f32> {
    let t = texel();
    let c = sample(uv);
    // Tuned on iPhone low-light footage: 40 (0.02) takes most of the
    // speckle and keeps skin and hair; past about 70 skin turns waxy.
    let s = mix(0.0001, 0.05, clamp(params.strength / 100.0, 0.0, 1.0));
    let range = 1.0 / (2.0 * s * s);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var y: i32 = -3; y <= 3; y++) {
        for (var x: i32 = -3; x <= 3; x++) {
            let n = sample(uv + vec2<f32>(f32(x), f32(y)) * t).rgb;
            let d = n - c.rgb;
            let w = exp(-f32(x * x + y * y) / 8.0 - dot(d, d) * range);
            sum += n * w;
            total += w;
        }
    }
    return vec4<f32>(sum / total, c.a);
}
