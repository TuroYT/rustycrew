// The plate of the name: brushed steel under dark green lacquer, scribed, then cut by four heads.
// One quad, one shader, drawn only while something moves.
const FRAG = `#version 300 es
precision highp float;
uniform vec2 res;        // canvas in pixels
uniform vec4 box;        // the drawing on the canvas: left, top, width, height
uniform float unit;      // pixels per unit of the drawing
uniform float px;        // pixels per CSS pixel
uniform sampler2D plate, grain;
uniform float t;         // cutting, 0 to 1
uniform float lost;      // seconds since the cutting began
uniform float span;      // seconds it takes
uniform float ends[10];
uniform vec2 centre[10];
uniform vec2 light;
uniform vec2 head[4];
uniform float on;        // heads burning
uniform vec4 rules;      // cap and base lines of both rows
uniform vec3 gear;       // centre and scale of the C
out vec4 color;

float n(vec2 p){ return texture(grain, p).r; }
float stroke(vec2 q, float w, float h){ return n(q / vec2(w, h) / 256.); }
vec4 at(vec2 p){
  vec2 uv = (p - box.xy) / box.zw;
  vec4 s = texture(plate, uv);
  float d = (s.r * 255. - 128.) / 127. * 32. * unit;
  vec2 o = max(abs(uv - .5) - .5, 0.) * box.zw;
  return vec4(d + length(o), s.g, s.b, 0.);
}
float near(float v, float w){ return 1. - smoothstep(w * .5, w * .5 + 1., abs(v)); }

// Steel brushed along x: the light stretches across the brushing.
vec3 steel(vec2 p, out float shine){
  vec2 q = p / px;
  // Strokes of the brush by length and height in CSS pixels.
  float s = stroke(q, 900., 5.) * .22 + stroke(q + 91., 320., 1.7) * .38 + stroke(q + 37., 130., .9) * .40;
  s = s * 2. - 1.;
  float dx = (p.x - light.x) / (res.x * .26), dy = (p.y - light.y) / (res.y * .95);
  float a = dx + s * .42;
  shine = exp(-a * a) * exp(-dy * dy);
  float wide = exp(-dx * dx * .22) * exp(-dy * dy * .35);
  float fine = stroke(q + 13., 210., 1.1) - .5;
  return vec3(.47, .50, .53) * (.50 + .62 * wide + s * .20 + fine * .26) + vec3(.9, .94, 1.) * shine * (.40 + fine * .30);
}

vec3 dyed(vec2 p, float d, float cutAge){
  float shine; vec3 m = steel(p, shine);
  vec2 q = p / px;
  // Dye goes on with a wide brush: long laps, thinner where the brush lifted.
  float lap = stroke(q + 400., 760., 46.) * .5 + stroke(q + 77., 420., 9.) * .3 + stroke(q, 190., 1.6) * .2;
  float thin = .05 + smoothstep(.52, .88, lap) * .22;
  float lum = dot(m, vec3(.33));
  vec3 dye = mix(vec3(.030, .048, .040), vec3(.105, .155, .130), smoothstep(.10, .92, lum)) + vec3(.55, .66, .60) * shine * .14;
  vec3 c = mix(dye, m * vec3(.62, .74, .68), clamp(thin, 0., 1.));
  // Heat takes the dye off beside a cut and colours the steel.
  if (cutAge > 0.) {
    float b = smoothstep(4.6 * px, 1.8 * px, d + n(q * .021) * 1.6 * px) * smoothstep(0., .25, cutAge);
    c = mix(c, m * vec3(1.02, .80, .60), b * .8);
  }
  return c;
}

float scribed(vec2 p, float d){
  float g = n(p / px * vec2(.013, .017)) * .55 + .45;
  float l = near(d, 1.35 * px) * 1.15;
  float r = 0.;
  for (int i = 0; i < 4; i++) r = max(r, near(p.y - rules[i], .7 * px));
  vec2 c = p - gear.xy; float k = length(c);
  r = max(r, near(k - 59. * gear.z, .7 * px)); r = max(r, near(k - 101. * gear.z, .7 * px)); r = max(r, near(k - 124. * gear.z, .7 * px));
  float arm = 146. * gear.z;
  if (k < arm) { r = max(r, near(c.y, .7 * px)); r = max(r, near(c.x, .7 * px)); }
  return clamp(max(l, r * .42) * g, 0., 1.);
}

void main(){
  vec2 p = vec2(gl_FragCoord.x, res.y - gl_FragCoord.y);
  vec4 s = at(p);
  float d = s.x;
  int L = clamp(int((s.z * 255. - 12.) / 25. + .5), 0, 9);
  float age = (t - s.y) * span;                       // seconds since the nearest point was cut
  float since = lost - ends[L] * span - .05;          // seconds since the letter came loose
  bool loose = t > 0. && since > 0.;
  float cutAge = t > 0. && s.y < t ? age : -1.;
  vec3 c = dyed(p, abs(d), cutAge);
  c = mix(c, vec3(.86, .90, .84), scribed(p, d) * .92);

  if (loose) {
    // The rust under the sheet, in the shadow of the edge.
    vec2 toLight = normalize(light - box.xy - centre[L] * unit + vec2(.001, -res.y * .55));
    float deep = 17. * unit * clamp(since * 2.4, 0., 1.);
    float shade = 0., wall = at(p + toLight * 2.2 * px).x;
    for (int i = 1; i <= 4; i++) shade += smoothstep(-3. * px, 3. * px, at(p + toLight * deep * float(i) * .3).x);
    shade *= .25;
    float down = clamp((p.y - box.y) / box.w, 0., 1.);
    vec2 q = p / px;
    float rust = n(q / 256. / 19.) * .30 + n(q / 256. / 5.) * .30 + n(q / 256. / 1.3) * .40;
    vec3 floor_ = mix(vec3(1., .44, .19), vec3(.70, .165, .03), down) * (.74 + rust * .50);
    floor_ += vec3(1., .75, .5) * exp(-pow((p.x - light.x) / (res.x * .3), 2.)) * .10;
    floor_ = mix(floor_, floor_ * vec3(.20, .13, .13), shade);
    floor_ += vec3(1., .6, .2) * exp(-since * 2.6) * .55;
    // The thickness of the sheet, lit where it faces the light.
    vec2 e = vec2(1.5 * px, 0.);
    vec2 g = vec2(at(p + e.xy).x - at(p - e.xy).x, at(p + e.yx).x - at(p - e.yx).x);
    g = length(g) > .001 ? normalize(g) : vec2(0.);
    float face = dot(-g, toLight);
    float edge = smoothstep(-3.1 * px, -2.1 * px, d);
    vec3 side = mix(vec3(.10, .08, .10), vec3(.86, .85, .86), smoothstep(.05, .95, face));
    vec3 hole = mix(floor_, side, edge);
    // The piece drops away.
    float f = since / .62;
    if (f < 1.) {
      vec2 o = box.xy + centre[L] * unit;
      float k = 1. - .22 * f * f, r = (float(L % 2) * 2. - 1.) * .09 * f * f;
      vec2 v = (p - o - vec2(0., 26. * unit * f * f)) / k;
      v = o + mat2(cos(r), -sin(r), sin(r), cos(r)) * v;
      vec4 z = at(v);
      int Z = clamp(int((z.z * 255. - 12.) / 25. + .5), 0, 9);
      vec3 piece = dyed(v, 0., -1.) * (1. - .72 * f);
      hole = mix(hole, piece, (Z == L ? smoothstep(1., -1., z.x) : 0.) * (1. - smoothstep(.72, 1., f)));
    }
    c = mix(c, hole, smoothstep(.8, -.8, d));
  }
  float open_ = loose ? clamp(1. - since * 7., 0., 1.) : 1.;   // the cut stays black until the piece moves
  if (cutAge >= 0. && open_ > 0.) {
    float hot = exp(-age * 2.3);
    vec3 kerf = mix(vec3(.02, .025, .02), mix(vec3(1., .30, .05), vec3(1., .93, .75), smoothstep(.55, 1., hot)), smoothstep(.04, .5, hot));
    c = mix(c, kerf, near(d, 2.6 * px) * open_);
    c += vec3(1., .38, .10) * exp(-abs(d) / (3.5 * px)) * hot * hot * .55 * open_;
  }
  for (int i = 0; i < 4; i++) {
    float r = length(p - head[i]) / px;
    c += on * (vec3(1., .96, .88) * exp(-r * r * .10) + vec3(1., .55, .25) * exp(-r * .16) * .42);
  }
  // The far end of the sheet, and a little noise against bands.
  c *= 1. - .22 * smoothstep(.55, 1.05, length((p - res * vec2(.42, .4)) / res));
  c += (n(p * .0039) - .5) * .012;
  color = vec4(c, 1.);
}`;

/** `lent` says whether the canvas is here now: the gears use it too. */
export function makePlate(canvas, gl, sparks, place, meta, picture, lent) {
  const build = (type, text) => {
    const s = gl.createShader(type);
    gl.shaderSource(s, text); gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
    return s;
  };
  const program = gl.createProgram();
  gl.attachShader(program, build(gl.VERTEX_SHADER, `#version 300 es
void main(){ gl_Position = vec4(vec2(gl_VertexID & 1, gl_VertexID >> 1) * 4. - 1., 0., 1.); }`));
  gl.attachShader(program, build(gl.FRAGMENT_SHADER, FRAG));
  gl.linkProgram(program);
  gl.useProgram(program);
  const u = name => gl.getUniformLocation(program, name);
  const textures = [], texture = (slot, fill, wrap) => {
    gl.activeTexture(gl.TEXTURE0 + slot);
    gl.bindTexture(gl.TEXTURE_2D, textures[slot] = gl.createTexture());
    fill();
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    for (const side of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, side, wrap);
  };
  texture(0, () => gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, picture), gl.CLAMP_TO_EDGE);
  const noise = new Uint8Array(256 * 256);
  let seed = 7;
  for (let i = 0; i < noise.length; i++) noise[i] = (seed = (seed * 16807) % 2147483647) & 255;
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  texture(1, () => gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, 256, 256, 0, gl.RED, gl.UNSIGNED_BYTE, noise), gl.REPEAT);
  gl.uniform1i(u("plate"), 0); gl.uniform1i(u("grain"), 1);
  gl.uniform1fv(u("ends"), meta.ends); gl.uniform2fv(u("centre"), meta.centres.flat());
  const SPAN = 3.6;
  gl.uniform1f(u("span"), SPAN);
  const where = Object.fromEntries(["res", "box", "unit", "px", "t", "lost", "light", "head", "on", "rules", "gear"].map(k => [k, u(k)]));

  const ink = sparks.getContext("2d");
  let W = 0, H = 0, px = 1, frame = 0, began = 0, state = "marked", grains = [], last = 0;
  const light = { x: -.25, y: .1, tx: .30, ty: .28 };
  const box = { x: 0, y: 0, w: 1, h: 1 };

  function resize() {
    const r = canvas.getBoundingClientRect(), b = place.getBoundingClientRect();
    if (!r.width || !lent()) return;
    // Never more than what an ordinary laptop fills in time.
    px = Math.min(devicePixelRatio || 1, Math.sqrt(3e6 / (r.width * r.height)), 2);
    W = Math.round(r.width * px); H = Math.round(r.height * px);
    for (const c of [canvas, sparks]) { c.width = W; c.height = H; }
    Object.assign(box, { x: (b.left - r.left) * px, y: (b.top - r.top) * px, w: b.width * px, h: b.height * px });
    gl.viewport(0, 0, W, H);
    draw(performance.now());
  }
  const headAt = (track, at) => {
    let a = 0, b = track.length - 1;
    while (a < b - 1) { const m = (a + b) >> 1; track[m][2] <= at ? a = m : b = m; }
    const [p, q] = [track[a], track[b]], k = Math.min(1, Math.max(0, (at - p[2]) / (q[2] - p[2] || 1)));
    return [p[0] + (q[0] - p[0]) * k, p[1] + (q[1] - p[1]) * k];
  };
  function draw(now) {
    if (!lent()) { if (state === "cutting") state = "cut"; grains = []; return; }
    gl.useProgram(program); gl.disable(gl.BLEND); gl.disable(gl.DEPTH_TEST);
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, textures[0]); gl.activeTexture(gl.TEXTURE1); gl.bindTexture(gl.TEXTURE_2D, textures[1]);
    const unit = box.w / meta.w;
    const lost = state === "marked" ? 0 : state === "cut" ? 99 : (now - began) / 1000;
    const t = Math.min(lost / SPAN, 1), burning = state === "cutting" && t < 1;
    const heads = meta.heads.map(track => headAt(track, t * 1000)).map(([x, y]) => [box.x + x * unit, box.y + y * unit]);
    gl.uniform2f(where.res, W, H); gl.uniform4f(where.box, box.x, box.y, box.w, box.h);
    gl.uniform1f(where.unit, unit); gl.uniform1f(where.px, px);
    gl.uniform1f(where.t, t); gl.uniform1f(where.lost, lost); gl.uniform1f(where.on, burning ? 1 : 0);
    gl.uniform2f(where.light, light.x * W, light.y * H); gl.uniform2fv(where.head, heads.flat());
    const row = y => box.y + y * unit;
    gl.uniform4f(where.rules, row(meta.rules[0]), row(meta.rules[1]), row(meta.rules[2]), row(meta.rules[3]));
    gl.uniform3f(where.gear, box.x + meta.gear[0] * unit, box.y + meta.gear[1] * unit, meta.gear[2] * unit);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    spark(now, burning ? heads : []);
    if (state === "cutting" && lost > SPAN + 1.6) { state = "cut"; }
  }
  function spark(now, heads) {
    const dt = Math.min((now - last) / 1000, .04); last = now;
    if (!heads.length && !grains.length) return;
    ink.clearRect(0, 0, W, H);
    for (const [x, y] of heads) for (let i = 0; i < 2; i++) {
      const a = Math.random() * Math.PI * 2, v = (60 + Math.random() * 260) * px;
      grains.push({ x, y, vx: Math.cos(a) * v, vy: Math.sin(a) * v - 60 * px, life: .16 + Math.random() * .34, age: 0 });
    }
    ink.lineCap = "round";
    for (const g of grains) {
      g.age += dt; g.vy += 1500 * px * dt; g.x += g.vx * dt; g.y += g.vy * dt;
      const k = 1 - g.age / g.life;
      if (k <= 0) continue;
      ink.strokeStyle = `rgb(255 ${150 + 100 * k} ${60 + 150 * k * k} / ${k})`;
      ink.lineWidth = 1.1 * px;
      ink.beginPath(); ink.moveTo(g.x, g.y); ink.lineTo(g.x - g.vx * .022, g.y - g.vy * .022); ink.stroke();
    }
    grains = grains.filter(g => g.age < g.life);
  }
  function tick(now) {
    frame = 0;
    light.x += (light.tx - light.x) * .07; light.y += (light.ty - light.y) * .07;
    draw(now);
    const still = Math.hypot(light.tx - light.x, light.ty - light.y) < .0008;
    if (!still || state === "cutting" || grains.length) wake();
  }
  const wake = () => { frame ||= requestAnimationFrame(tick); };
  return {
    resize,
    light(x, y) { light.tx = x; light.ty = y; wake(); },
    calm() { light.x = light.tx; light.y = light.ty; draw(performance.now()); },
    cut(now) { if (now) { state = "cut"; draw(performance.now()); } else { state = "cutting"; began = performance.now(); wake(); } },
    mark() { state = "marked"; grains = []; ink.clearRect(0, 0, W, H); draw(performance.now()); },
    // For photographs: the sheet a given number of seconds into the cutting.
    at(seconds) { state = "cutting"; began = performance.now() - seconds * 1000; draw(performance.now()); },
    get state() { return state; },
  };
}
