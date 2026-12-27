// Primeiro passo: o caminho do console até a TV. Mistura com o quadro anterior
// e, fora do RGB, codifica e decodifica a cor como faz o NTSC.
//
// Um ponto do SNES dura 2/3 de ciclo da subportadora de cor, e cada linha
// começa 1/3 de ciclo adiante da outra. A saída tem quatro amostras por ponto,
// ou seja, seis por ciclo.
VARYING vec2 v_uv;
uniform sampler2D u_tex;
uniform sampler2D u_before;
uniform vec2 u_size;    // imagem de entrada, em pontos
uniform vec2 u_out;     // imagem de saída, em pontos
uniform float u_blend;
uniform float u_signal; // 0 RGB, 1 S-Video, 2 composto, 3 antena
uniform float u_time;

const float TURN = 6.2831853;

vec3 source(vec2 uv) {
    uv = (floor(uv * u_size) + 0.5) / u_size;
    return mix(TEXTURE(u_tex, uv).rgb, TEXTURE(u_before, uv).rgb, u_blend);
}

vec3 to_yiq(vec3 c) {
    return vec3(dot(c, vec3(0.299, 0.587, 0.114)),
                dot(c, vec3(0.5959, -0.2746, -0.3213)),
                dot(c, vec3(0.2115, -0.5227, 0.3112)));
}

vec3 to_rgb(vec3 c) {
    return vec3(dot(c, vec3(1.0, 0.956, 0.619)),
                dot(c, vec3(1.0, -0.272, -0.647)),
                dot(c, vec3(1.0, -1.106, 1.703)));
}

float noise(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x) - 0.5;
}

void main() {
    if (u_signal < 0.5) {
        FRAGCOLOR = vec4(source(v_uv), 1.0);
        return;
    }
    float line = floor(v_uv.y * u_out.y);
    float x = floor(v_uv.x * u_out.x);
    float antenna = u_signal > 2.5 ? 1.0 : 0.0;
    // Sem sincronismo firme, cada linha treme um pouco.
    x += antenna * noise(vec2(line, u_time * 61.0)) * 1.6;
    vec3 sum = vec3(0.0);
    for (int n = -18; n <= 18; n++) {
        float i = float(n);
        float at = x + i;
        vec3 c = to_yiq(source(vec2((at + 0.5) / u_out.x, v_uv.y)));
        float phase = TURN * (at / 6.0 + line / 3.0);
        vec2 carrier = vec2(cos(phase), sin(phase));
        float slow = (1.0 + cos(TURN * i / 36.0)) / 36.0;
        if (u_signal < 1.5) {
            sum += vec3(c.x * max(0.0, 1.0 - abs(i) / 3.0) / 3.0, c.yz * slow);
        } else {
            // Tudo em um fio só: o brilho e a cor se contaminam.
            float wire = c.x + dot(c.yz, carrier);
            float narrow = max(0.0, 1.0 - abs(i) / 6.0) / 6.0;
            sum += vec3(wire * narrow, 2.0 * wire * carrier * slow);
        }
    }
    if (antenna > 0.5) {
        // Chuvisco e o fantasma do sinal refletido.
        sum.x += 0.09 * noise(vec2(x, line) + u_time * vec2(97.0, 41.0));
        sum.x += 0.07 * (to_yiq(source(v_uv - vec2(9.0 / 256.0, 0.0))).x - sum.x);
        sum.yz += 0.05 * noise(vec2(floor(x / 9.0), line) + u_time * vec2(53.0, 83.0));
    }
    FRAGCOLOR = vec4(clamp(to_rgb(sum), 0.0, 1.0), 1.0);
}
