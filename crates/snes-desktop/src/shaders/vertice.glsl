// Um triângulo que cobre a área toda.
ATTRIBUTE vec2 a_pos;
VARYING vec2 v_uv;
uniform float u_flip;

void main() {
    v_uv = a_pos * 0.5 + 0.5;
    if (u_flip > 0.5) v_uv.y = 1.0 - v_uv.y;
    gl_Position = vec4(a_pos, 0.0, 1.0);
}
