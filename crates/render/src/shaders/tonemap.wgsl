// Farbkurve der Anzeige (blit.wgsl, common.wgsl, icon.wgsl): Filmkurve in der Rechnung der Engine im Farbraum AP1, 18 % Grau
// bleibt 18 % Grau. Ihre fünf Werte gibt das Programm vor. Sie sind an elf Aufnahmen aus dem GIANTS Editor angepasst
// (docs/ge-tests.md): Steigung und Fuß eindeutig, Schulter und Weiß nur schwach bestimmt. Umkehrung: render::film.
const FILM_SLOPE: f32 = 0.95;
const FILM_TOE_SCALE: f32 = 0.56;        // 1 − Fuß 0,44
const FILM_SHOULDER_SCALE: f32 = 0.36;   // 1 + Weiß 0,24 − Schulter 0,88
const FILM_WHITE: f32 = 1.24;
// Aus den Werten oben, als Zehnerlogarithmus der Helligkeit
const FILM_TOE_MATCH: f32 = -0.25755018;
const FILM_STRAIGHT_MATCH: f32 = 0.84702387;
const FILM_SHOULDER_MATCH: f32 = 0.07929192;

const AP1_LUMA: vec3f = vec3f(0.2722287, 0.6740818, 0.0536895);

fn srgb_to_ap1(c: vec3f) -> vec3f {
    return vec3f(
        dot(c, vec3f(0.613191, 0.339512, 0.047366)),
        dot(c, vec3f(0.070207, 0.916336, 0.013450)),
        dot(c, vec3f(0.020619, 0.109567, 0.869607)),
    );
}

fn ap1_to_srgb(c: vec3f) -> vec3f {
    return vec3f(
        dot(c, vec3f(1.704791, -0.621690, -0.083242)),
        dot(c, vec3f(-0.130264, 1.140828, -0.010550)),
        dot(c, vec3f(-0.024009, -0.129000, 1.153248)),
    );
}

fn film(color: vec3f) -> vec3f {
    var c = max(srgb_to_ap1(color), vec3f(0.0));
    c = mix(vec3f(dot(c, AP1_LUMA)), c, 0.96);
    let l = log2(max(c, vec3f(1e-6))) * 0.30103;
    let line = FILM_SLOPE * (l + FILM_STRAIGHT_MATCH);
    let toe = 2.0 * FILM_TOE_SCALE / (1.0 + exp(-2.0 * FILM_SLOPE / FILM_TOE_SCALE * (l - FILM_TOE_MATCH)));
    let shoulder = FILM_WHITE - 2.0 * FILM_SHOULDER_SCALE / (1.0 + exp(2.0 * FILM_SLOPE / FILM_SHOULDER_SCALE * (l - FILM_SHOULDER_MATCH)));
    let t = smoothstep(vec3f(FILM_TOE_MATCH), vec3f(FILM_SHOULDER_MATCH), l);
    var o = mix(select(line, toe, l < vec3f(FILM_TOE_MATCH)), select(line, shoulder, l > vec3f(FILM_SHOULDER_MATCH)), t);
    o = mix(vec3f(dot(o, AP1_LUMA)), o, 0.93);
    return clamp(ap1_to_srgb(max(o, vec3f(0.0))), vec3f(0.0), vec3f(1.0));
}
