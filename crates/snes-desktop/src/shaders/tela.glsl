// Segundo passo: amplia a imagem e imita a tela.
VARYING vec2 v_uv;
uniform sampler2D u_tex;
uniform vec2 u_size;     // imagem de entrada, em pontos
uniform vec2 u_cells;    // pontos do console: 256 por linha
uniform vec2 u_out;      // área na tela, em pixels
uniform vec2 u_corner;   // canto da área, em pixels
uniform float u_pixels;  // 0 nítidos, 1 uniformes, 2 suaves, 3 Scale2x, 4 xBR
uniform float u_mask;    // 0 nenhuma, 1 Trinitron, 2 fendas, 3 pontos, 4 LCD
uniform float u_scan;
uniform float u_depth;   // força da máscara
uniform float u_curve;
uniform float u_glow;
uniform vec3 u_image;    // brilho, contraste e saturação; 1 é neutro

const float TURN = 6.2831853;

vec3 texel(vec2 cell) {
    return TEXTURE(u_tex, (cell + 0.5) / u_size).rgb;
}

bool same(vec3 a, vec3 b) {
    vec3 d = abs(a - b);
    return max(d.r, max(d.g, d.b)) < 0.02;
}

float far(vec3 a, vec3 b) {
    vec3 d = a - b;
    return abs(dot(d, vec3(0.299, 0.587, 0.114))) * 1.5
         + abs(dot(d, vec3(-0.169, -0.331, 0.5))) * 0.4
         + abs(dot(d, vec3(0.5, -0.419, -0.081))) * 0.4;
}

// Scale2x: cada ponto vira quatro, e os cantos seguem as diagonais.
vec3 scale2x(vec2 pos) {
    vec2 cell = floor(pos);
    vec2 side = sign(pos - cell - 0.5 + 0.0001);
    vec3 e = texel(cell);
    vec3 v = texel(cell + vec2(0.0, side.y));
    vec3 h = texel(cell + vec2(side.x, 0.0));
    vec3 v2 = texel(cell - vec2(0.0, side.y));
    vec3 h2 = texel(cell - vec2(side.x, 0.0));
    return same(v, h) && !same(v, h2) && !same(h, v2) ? h : e;
}

// xBR: decide se uma borda corta o canto do ponto e em que inclinação. As
// letras seguem a vizinhança da descrição original de Hyllian; `q` é a posição
// a partir do centro, com o canto em estudo embaixo à direita. Devolve quanto
// da cor vizinha entra.
float corner(vec3 e, vec3 b, vec3 c, vec3 d, vec3 f, vec3 g, vec3 h, vec3 i,
             vec3 f4, vec3 h5, vec3 i4, vec3 i5, vec2 q, float soft) {
    if (same(e, f) || same(e, h)) return 0.0;
    float along = far(e, c) + far(e, g) + far(i, f4) + far(i, h5) + 4.0 * far(h, f);
    float across = far(h, d) + far(h, i5) + far(f, i4) + far(f, b) + 4.0 * far(e, i);
    if (along >= across) return 0.0;
    float fg = far(f, g);
    float hc = far(h, c);
    float line = q.x + q.y - 0.5;
    if (2.0 * fg <= hc && !same(e, g) && !same(d, g)) {
        line = max(line, 0.5 * q.x + q.y - 0.25);
    }
    if (fg >= 2.0 * hc && !same(e, c) && !same(b, c)) {
        line = max(line, q.x + 0.5 * q.y - 0.25);
    }
    return smoothstep(-soft, soft, line);
}

vec3 xbr(vec2 pos) {
    vec2 o = floor(pos);
    vec2 q = pos - o - 0.5;
    float soft = clamp(0.7 * u_size.y / u_out.y, 0.05, 0.5);
    vec3 a1 = texel(o + vec2(-1.0, -2.0));
    vec3 b1 = texel(o + vec2(0.0, -2.0));
    vec3 c1 = texel(o + vec2(1.0, -2.0));
    vec3 a0 = texel(o + vec2(-2.0, -1.0));
    vec3 a = texel(o + vec2(-1.0, -1.0));
    vec3 b = texel(o + vec2(0.0, -1.0));
    vec3 c = texel(o + vec2(1.0, -1.0));
    vec3 c4 = texel(o + vec2(2.0, -1.0));
    vec3 d0 = texel(o + vec2(-2.0, 0.0));
    vec3 d = texel(o + vec2(-1.0, 0.0));
    vec3 e = texel(o);
    vec3 f = texel(o + vec2(1.0, 0.0));
    vec3 f4 = texel(o + vec2(2.0, 0.0));
    vec3 g0 = texel(o + vec2(-2.0, 1.0));
    vec3 g = texel(o + vec2(-1.0, 1.0));
    vec3 h = texel(o + vec2(0.0, 1.0));
    vec3 i = texel(o + vec2(1.0, 1.0));
    vec3 i4 = texel(o + vec2(2.0, 1.0));
    vec3 g5 = texel(o + vec2(-1.0, 2.0));
    vec3 h5 = texel(o + vec2(0.0, 2.0));
    vec3 i5 = texel(o + vec2(1.0, 2.0));
    vec3 color = e;
    // Os quatro cantos: a mesma conta, girando a vizinhança.
    color = mix(color, far(e, f) <= far(e, h) ? f : h,
                corner(e, b, c, d, f, g, h, i, f4, h5, i4, i5, q, soft));
    color = mix(color, far(e, b) <= far(e, f) ? b : f,
                corner(e, d, a, h, b, i, f, c, b1, f4, c1, c4, vec2(-q.y, q.x), soft));
    color = mix(color, far(e, d) <= far(e, b) ? d : b,
                corner(e, h, g, f, d, c, b, a, d0, b1, a0, a1, -q, soft));
    color = mix(color, far(e, h) <= far(e, d) ? h : d,
                corner(e, f, i, b, h, a, d, g, h5, d0, g5, g0, vec2(q.y, -q.x), soft));
    return color;
}

vec3 enlarge(vec2 uv) {
    vec2 pos = uv * u_size;
    if (u_pixels < 0.5) return texel(floor(pos));
    if (u_pixels < 1.5) {
        // Só a fração de pixel que cai entre dois pontos é misturada.
        vec2 cell = floor(pos - 0.5) + 0.5;
        vec2 ratio = max(u_out / u_size, 1.0);
        vec2 t = clamp((pos - cell - 0.5) * ratio + 0.5, 0.0, 1.0);
        return TEXTURE(u_tex, (cell + t) / u_size).rgb;
    }
    if (u_pixels < 2.5) return TEXTURE(u_tex, uv).rgb;
    if (u_pixels < 3.5) return scale2x(pos);
    return xbr(pos);
}

// Média, na largura `w` de um pixel da tela, de uma fresta que se repete a cada
// ponto. Evita o desenho irregular quando a ampliação não é inteira.
float gap(float at, float width, float w) {
    float a = at - w * 0.5;
    float b = at + w * 0.5;
    float first = floor(a) * width + min(fract(a), width);
    float last = floor(b) * width + min(fract(b), width);
    return (last - first) / w;
}

vec3 mask() {
    // Em telas de muita resolução, a trama engrossa para continuar visível.
    float grain = max(1.0, floor(u_out.y / 1000.0 + 0.4));
    vec2 p = floor((gl_FragCoord.xy - u_corner) / grain);
    if (u_mask > 1.5 && u_mask < 2.5) {
        // Fendas: colunas vizinhas têm as emendas desencontradas.
        float column = mod(floor(p.x / 3.0), 2.0);
        if (mod(p.y + column * 2.0, 4.0) < 1.0) return vec3(1.0 - u_depth * 0.8);
    } else if (u_mask > 2.5) {
        p.x += mod(p.y, 2.0) * 1.5;
    }
    float stripe = mod(floor(p.x), 3.0);
    vec3 on = vec3(stripe < 0.5, stripe > 0.5 && stripe < 1.5, stripe > 1.5);
    return mix(vec3(1.0 - u_depth), vec3(1.0), on);
}

void main() {
    vec2 uv = v_uv;
    float inside = 1.0;
    if (u_curve > 0.0) {
        vec2 c = uv * 2.0 - 1.0;
        c += c * c.yx * c.yx * u_curve * vec2(0.09, 0.12);
        uv = c * 0.5 + 0.5;
        // Cantos arredondados.
        vec2 half_size = u_out * 0.5;
        float radius = 0.07 * u_curve * u_out.y;
        vec2 edge = abs(c) * half_size - half_size + radius;
        float distance = length(max(edge, 0.0)) + min(max(edge.x, edge.y), 0.0) - radius;
        inside = clamp(0.5 - distance, 0.0, 1.0);
        inside *= 1.0 - 0.22 * u_curve * dot(c, c) * 0.5;
    }
    vec3 color = enlarge(clamp(uv, 0.0, 1.0));

    if (u_scan + u_glow > 0.0 || u_mask > 0.5) {
        color = pow(color, vec3(2.2));
        if (u_glow > 0.0) {
            vec3 around = vec3(0.0);
            float total = 0.0;
            for (int y = -2; y <= 2; y++) {
                for (int x = -2; x <= 2; x++) {
                    vec2 o = vec2(float(x), float(y));
                    float weight = exp(-0.35 * dot(o, o));
                    vec2 at = clamp(uv + o * 1.4 / u_cells, 0.0, 1.0);
                    around += pow(TEXTURE(u_tex, at).rgb, vec3(2.2)) * weight;
                    total += weight;
                }
            }
            color += around / total * u_glow * 0.55;
        }
        if (u_scan > 0.0) {
            // O feixe engorda no que é claro, e a linha escura quase some.
            float w = u_cells.y / u_out.y * 0.5 * TURN;
            float wave = cos(TURN * uv.y * u_cells.y) * sin(w) / w;
            float light = sqrt(clamp(max(color.r, max(color.g, color.b)), 0.0, 1.0));
            float dark = 0.5 + 0.5 * wave;
            color *= 1.0 + 0.45 * u_scan;
            color *= 1.0 - u_scan * (1.0 - 0.45 * light) * dark;
        }
        if (u_mask > 3.5) {
            vec2 at = uv * u_cells;
            vec2 w = u_cells / u_out;
            float lit = (1.0 - gap(at.x, 0.2, w.x)) * (1.0 - gap(at.y, 0.2, w.y));
            color *= mix(1.0, lit, u_depth) * (1.0 + 0.25 * u_depth);
        } else if (u_mask > 0.5) {
            // Devolve parte da luz que a máscara tira.
            color *= mask() * (1.0 + 0.95 * u_depth);
        }
        color = pow(clamp(color, 0.0, 1.0), vec3(1.0 / 2.2));
    }

    color = (color - 0.5) * u_image.y + 0.5;
    color *= u_image.x;
    float gray = dot(color, vec3(0.299, 0.587, 0.114));
    color = mix(vec3(gray), color, u_image.z);
    FRAGCOLOR = vec4(clamp(color, 0.0, 1.0) * inside, 1.0);
}
