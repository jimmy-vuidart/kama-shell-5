// The backdrop of the splash on one screen: the radial gradient of the
// theme, its micro-grid, four halos of its accent drifting in the global space, and,
// during the reveal, a growing circle through which the desktop shows.
// Everything is in logical pixels. The renderer prepends the version.
precision highp float;

uniform float alpha;
uniform vec2 size;
varying vec2 v_coords;

// Where the screen is in the global space.
uniform vec2 screen_origin;
// Seconds of the splash: the halos drift with it.
uniform float time;
// How much of the backdrop shows over black: it fades in.
uniform float fade;
// The circle of the reveal: centre (global), radius, progress from 0 to 1.
// A negative radius: no reveal yet.
uniform vec4 wave;
// One pixel of the screen, in logical pixels.
uniform float pixel;
// The colors of the theme (`splash::Inks`).
uniform vec3 backdrop_light;
uniform vec3 backdrop_middle;
uniform vec3 backdrop_edge;
uniform vec3 halo_color;
uniform vec3 halo_deep;
uniform vec3 halo_pale;
uniform vec3 glow_color;
uniform vec3 light_color;

// A halo: opaque `a` at its centre, 45 % of it halfway, nothing at `r`.
float halo(vec2 global, vec2 center, float r, float a) {
    float d = length(global - center) / r;
    if (d >= 1.0) {
        return 0.0;
    }
    return d < 0.45 ? mix(a, a * 0.45, d / 0.45) : mix(a * 0.45, 0.0, (d - 0.45) / 0.55);
}

vec3 over(vec3 under, vec3 color, float a) {
    return mix(under, color, a);
}

void main() {
    vec2 p = v_coords * size;
    vec2 global = p + screen_origin;

    // The gradient, lit from the top, a little right of the middle.
    vec2 light = vec2(0.52 * size.x, 0.0);
    float d = length(p - light) / (length(size) * 0.8);
    vec3 c0 = backdrop_light;
    vec3 c1 = backdrop_middle;
    vec3 c2 = backdrop_edge;
    vec3 color = d < 0.52 ? mix(c0, c1, d / 0.52) : mix(c1, c2, clamp((d - 0.52) / 0.48, 0.0, 1.0));

    // The micro-grid, faded out away from the light.
    vec3 gold = halo_color;
    vec2 cell = mod(p, 44.0);
    float line = (cell.x < pixel || cell.y < pixel) ? 1.0 : 0.0;
    float reach = clamp(1.0 - length(p - light) / (max(size.x, size.y) * 0.9), 0.0, 1.0);
    color = over(color, gold, 0.048 * line * reach);

    // The halos, drifting slowly across the screens.
    float k = time;
    color = over(color, gold,
        halo(global, vec2(2600.0 + 900.0 * sin(k * 0.23), 380.0 + 160.0 * cos(k * 0.31)), 1300.0, 0.17));
    color = over(color, halo_deep,
        halo(global, vec2(4700.0 + 700.0 * cos(k * 0.19 + 1.0), 1100.0 + 140.0 * sin(k * 0.27)), 1100.0, 0.15));
    vec3 pale = halo_pale;
    color = over(color, pale,
        halo(global, vec2(900.0 + 500.0 * sin(k * 0.17 + 2.0), 700.0 + 200.0 * cos(k * 0.21)), 900.0, 0.10));
    color = over(color, pale,
        halo(global, vec2(6500.0 + 450.0 * cos(k * 0.21 + 3.0), 300.0 + 160.0 * sin(k * 0.25)), 900.0, 0.10));

    // Over black, while it fades in. Premultiplied from here on.
    vec4 backdrop = vec4(color * fade, 1.0);
    if (wave.z < 0.0) {
        gl_FragColor = backdrop * alpha;
        return;
    }

    float r = wave.z;
    float u = wave.w;
    float dist = length(global - wave.xy);
    // Inside the circle, the desktop: veiled near the rim, clear behind it.
    float band = 700.0;
    float veil = 0.85 * smoothstep(r - band, r, dist);
    vec4 inside = backdrop * veil;
    // A warm glow just inside the rim, so that the wave reads as light.
    float warm = 0.22 * (1.0 - u) * clamp((dist - (r - 260.0)) / 260.0, 0.0, 1.0);
    inside = vec4(glow_color * warm, warm) + inside * (1.0 - warm);
    // Smoothed over a pixel of the screen.
    float outside = smoothstep(r - pixel * 0.5, r + pixel * 0.5, dist);
    vec4 result = mix(inside, backdrop, outside);

    // The rim: a thin ivory line on a gold glow.
    float rim = pow(1.0 - u, 0.6);
    float off = abs(dist - r);
    float glow = 0.35 * rim * (1.0 - smoothstep(0.0, 13.0, off));
    result = vec4(glow_color * glow, glow) + result * (1.0 - glow);
    float ivory = 0.85 * rim * (1.0 - smoothstep(1.1 - pixel * 0.5, 1.1 + pixel * 0.5, off));
    result = vec4(light_color * ivory, ivory) + result * (1.0 - ivory);

    gl_FragColor = result * alpha;
}
