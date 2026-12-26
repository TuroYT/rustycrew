// The open gear of the icon as a solid piece of metal. No library: one mesh, one shader.
// Units are those of the icon (assets/icon.svg): tip 124, base 101, hole 59, seven teeth.
const OPEN = 0.66, TIP = 124, BASE = 101, HOLE = 59, TEETH = 7, TAU = Math.PI * 2;

function rim() {
  const w = (TAU - 2 * OPEN) / (TEETH * 2 - 1), out = [[BASE, OPEN]];
  let a = OPEN;
  for (let t = 0; t < TEETH; t++) {
    const last = t === TEETH - 1, s = a + (t ? 0.16 * w : 0), e = a + w - (last ? 0 : 0.16 * w);
    for (let i = 0; i <= 5; i++) out.push([TIP, s + ((e - s) * i) / 5]);
    out.push([BASE, a + w]);
    a += w;
    if (!last) { for (let i = 1; i <= 5; i++) out.push([BASE, a + (w * i) / 5]); a += w; }
  }
  return out;
}

// Two rings of points with the same angles, extruded, with a chamfer on every edge.
function solid(outer, inner, thick, cut) {
  const n = outer.length, loop = [...outer, ...inner.slice().reverse()], m = loop.length;
  const normal = loop.map((p, i) => {
    const q = loop[(i + 1) % m], x = q[1] - p[1], y = p[0] - q[0], l = Math.hypot(x, y) || 1;
    return [x / l, y / l];
  });
  const dot = (a, b) => a[0] * b[0] + a[1] * b[1];
  const inset = loop.map((p, i) => {
    const a = normal[(i + m - 1) % m], b = normal[i], k = cut / Math.max(0.35, 1 + dot(a, b));
    return [p[0] - (a[0] + b[0]) * k, p[1] - (a[1] + b[1]) * k];
  });
  const v = [], put = (p, z, nx, ny, nz, face) => v.push(p[0], p[1], z, nx, ny, nz, face);
  const quad = (a, b, c, d) => { for (const p of [a, b, c, a, c, d]) put(...p); };
  for (let i = 0; i < m; i++) {
    const j = (i + 1) % m, e = normal[i];
    const soft = (k, l) => { const o = normal[k]; if (dot(o, e) < 0.9) return e; const x = o[0] + e[0], y = o[1] + e[1], h = Math.hypot(x, y); return [x / h, y / h]; };
    const a = soft((i + m - 1) % m), b = soft(j), r = 0.62, u = 0.78;
    quad([loop[i], -thick, ...a, 0, 0], [loop[j], -thick, ...b, 0, 0], [loop[j], -cut, ...b, 0, 0], [loop[i], -cut, ...a, 0, 0]);
    quad([loop[i], -cut, a[0] * r, a[1] * r, u, 0], [loop[j], -cut, b[0] * r, b[1] * r, u, 0], [inset[j], 0, b[0] * r, b[1] * r, u, 0], [inset[i], 0, a[0] * r, a[1] * r, u, 0]);
  }
  for (let i = 0; i < n - 1; i++) {
    const A = inset[i], B = inset[i + 1], C = inset[m - 2 - i], D = inset[m - 1 - i];
    quad([A, 0, 0, 0, 1, 1], [B, 0, 0, 0, 1, 1], [C, 0, 0, 0, 1, 1], [D, 0, 0, 0, 1, 1]);
  }
  return v;
}

function gearMesh() {
  const r = rim(), at = (q, a) => [q * Math.cos(a), q * Math.sin(a)];
  return solid(r.map(([q, a]) => at(q, a)), r.map(([, a]) => at(HOLE, a)), 26, 3);
}

function starMesh(R = 42, k = 0.21, h = 15) {
  const c = [[0, -R], [R, 0], [0, R], [-R, 0]], w = R * k, m = [[w, -w], [w, w], [-w, w], [-w, -w]], v = [], pts = [];
  c.forEach((p, i) => { const q = c[(i + 1) % 4], o = m[i]; for (let j = 0; j < 10; j++) { const t = j / 10, u = 1 - t; pts.push([0, 1].map((z) => u * u * p[z] + 2 * u * t * o[z] + t * t * q[z])); } });
  // Eight flat facets with a ridge to each point, like the rose of a compass.
  pts.forEach((p, i) => {
    const q = pts[(i + 1) % pts.length], ax = p[0], ay = p[1], bx = q[0], by = q[1], half = Math.floor(i / 5), o = m[half >> 1], tip = c[((half + 1) >> 1) % 4];
    let N = [h * (o[1] - tip[1]), h * (tip[0] - o[0]), tip[0] * o[1] - tip[1] * o[0]]; const g = Math.sign(N[2]) || 1, l = Math.hypot(...N) * g; N = N.map((x) => x / l);
    v.push(0, 0, h, ...N, 0, ax, ay, 0, ...N, 0, bx, by, 0, ...N, 0);
  });
  return v;
}

const VERT = `
attribute vec3 aP; attribute vec3 aN; attribute float aF;
uniform vec2 uC, uRes, uTilt, uOff; uniform float uU, uRot, uZ, uD, uGrow;
varying vec3 vN, vP; varying float vF, vH;
vec3 lean(vec3 p){ float a=uTilt.x,b=uTilt.y; p=vec3(p.x,p.y*cos(a)-p.z*sin(a),p.y*sin(a)+p.z*cos(a)); return vec3(p.x*cos(b)+p.z*sin(b),p.y,-p.x*sin(b)+p.z*cos(b)); }
void main(){
  float c=cos(uRot),s=sin(uRot); mat2 R=mat2(c,s,-s,c);
  vec3 p=vec3(R*(aP.xy*uGrow)+uOff,aP.z+uZ), n=vec3(R*aN.xy,aN.z);
  vP=vec3(R*aP.xy,aP.z); vN=lean(n); vF=aF; vH=vP.y/124.;
  p=lean(p); float f=uD/(uD-p.z);
  vec2 q=(uC+p.xy*uU*f)/uRes*2.-1.;
  gl_Position=vec4(q.x,-q.y,-p.z/1200.,1.);
}`;
const FRAG = `
precision highp float;
varying vec3 vN, vP; varying float vF, vH;
uniform vec3 uHi, uLo, uSun; uniform vec2 uTilt; uniform float uSpark, uFade;
float hash(float x){ return fract(sin(x*91.17)*4375.85); }
void main(){
  vec3 N=normalize(vN), H=normalize(uSun+vec3(0,0,1));
  vec3 c=mix(uHi,uLo,clamp(vH*.5+.5,0.,1.));
  float d=dot(N,uSun), light=.62+.5*max(d,0.)-.16*max(-d,0.);
  if(vF>.5){
    // The face was turned on a lathe: rings of fine grooves, and light that stays put while it spins.
    float r=length(vP.xy); vec2 e=vP.xy/r; vec3 T=vec3(-e.y,e.x,0.);
    float g=hash(floor(r*1.7)), g2=hash(floor(r*5.3)+7.);
    float t=dot(T,H)+(g-.5)*.05, streak=pow(max(0.,1.-t*t*9.),3.);
    light=.98+(g-.5)*.035+(g2-.5)*.03;
    c=c*light+vec3(1.,.86,.72)*streak*(.10+.09*g2);
  } else {
    float s=pow(max(dot(N,H),0.),40.);
    c=c*light+vec3(1.,.9,.8)*s*uSpark;
  }
  gl_FragColor=vec4(c,1.)*uFade;
}`;
const SHADE = `
precision highp float; varying vec3 vP; uniform float uRot,uSoft,uDark; uniform vec3 uInk;
void main(){
  vec2 p=vP.xy*2.; float r=length(p), a=mod(atan(p.y,p.x)-uRot,6.28318); if(a>3.14159)a-=6.28318;
  float w=(6.28318-1.32)/13., k=mod(abs(a)-(3.14159-w*.5)+w*40.,w*2.);
  float wave=.5+.5*cos((k-w*.5)*3.14159/w); float s=clamp(uSoft/26.,.08,.5); float tooth=smoothstep(.5-s,.5+s,wave);
  float o=mix(101.,124.,tooth), h=uSoft;
  float v=smoothstep(o+h,o-h,r)*smoothstep(59.-h,59.+h,r)*smoothstep(.66-h/90.,.66+h/90.,abs(a));
  gl_FragColor=vec4(uInk*v*uDark,v*uDark);
}`;

export const RUST = [[1, 0.478, 0.235], [0.761, 0.196, 0.047]];

export function forge(canvas, gl) {
  const make = (fs) => {
    const p = gl.createProgram();
    for (const [t, s] of [[gl.VERTEX_SHADER, VERT], [gl.FRAGMENT_SHADER, fs]]) { const h = gl.createShader(t); gl.shaderSource(h, s); gl.compileShader(h); gl.attachShader(p, h); }
    ['aP', 'aN', 'aF'].forEach((n, i) => gl.bindAttribLocation(p, i, n));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) console.error(gl.getProgramInfoLog(p));
    const at = {}; for (let i = 0; i < gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS); i++) { const n = gl.getActiveUniform(p, i).name; at[n] = gl.getUniformLocation(p, n); }
    return { p, at };
  };
  const metal = make(FRAG), shade = make(SHADE);
  const S = 124, sheet = []; for (const [x, y] of [[-S, -S], [S, -S], [S, S], [-S, -S], [S, S], [-S, S]]) sheet.push(x, y, 0, 0, 0, 1, 1);
  const mesh = (v) => { const b = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, b); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(v), gl.STATIC_DRAW); return { b, n: v.length / 7 }; };
  const gear = mesh(gearMesh()), star = mesh(starMesh()), flat = mesh(sheet);
  let W = 0, H = 0;
  const sun = (() => { const v = [-0.42, -0.62, 0.66], l = Math.hypot(...v); return v.map((x) => x / l); })();
  const draw = (prog, m, o) => {
    const { p, at } = prog; gl.useProgram(p); gl.bindBuffer(gl.ARRAY_BUFFER, m.b);
    [[0, 3, 0], [1, 3, 12], [2, 1, 24]].forEach(([i, n, off]) => { gl.enableVertexAttribArray(i); gl.vertexAttribPointer(i, n, gl.FLOAT, false, 28, off); });
    gl.uniform2f(at.uRes, W, H); gl.uniform2f(at.uC, o.x, o.y); gl.uniform1f(at.uU, o.u); gl.uniform1f(at.uRot, o.rot || 0);
    gl.uniform2f(at.uTilt, ...(o.tilt || [0, 0])); gl.uniform1f(at.uZ, o.z || 0); gl.uniform1f(at.uD, o.far || 900); gl.uniform2f(at.uOff, ...(o.off || [0, 0])); gl.uniform1f(at.uGrow, o.grow || 1);
    if (at.uHi) { const [a, b] = o.paint || RUST; gl.uniform3f(at.uHi, ...a); gl.uniform3f(at.uLo, ...b); gl.uniform3f(at.uSun, ...sun); gl.uniform1f(at.uSpark, o.spark ?? 0.35); gl.uniform1f(at.uFade, o.fade ?? 1); }
    if (at.uSoft) { gl.uniform1f(at.uSoft, o.soft); gl.uniform1f(at.uDark, o.dark); gl.uniform3f(at.uInk, 0.05, 0.06, 0.07); }
    gl.drawArrays(gl.TRIANGLES, 0, m.n);
  };
  return {
    size() {
      const d = Math.min(devicePixelRatio || 1, 2);
      W = canvas.clientWidth; H = canvas.clientHeight;
      canvas.width = Math.round(W * d); canvas.height = Math.round(H * d); gl.viewport(0, 0, canvas.width, canvas.height);
    },
    clear() { gl.clearColor(0, 0, 0, 0); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT); gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA); gl.depthFunc(gl.LEQUAL); },
    gear(o) { gl.enable(gl.DEPTH_TEST); draw(metal, gear, o); },
    star(o) { gl.enable(gl.DEPTH_TEST); draw(metal, star, { ...o, rot: o.rot || 0 }); },
    shadow(o) { gl.disable(gl.DEPTH_TEST); draw(shade, flat, { ...o, grow: 2 }); },
    get view() { return [W, H]; },
  };
}

/* ---- The two things the page draws with it ---- */
const PEARL = [[0.97, 0.955, 0.91], [0.84, 0.81, 0.75]];
/** The gear with its star, over its shadow on the ground. */
export function mount(on, o, star = 0, pulse = 0) {
  const flat = { ...o, tilt: [0, 0] };
  on.shadow({ ...flat, y: o.y + 16 * o.u, x: o.x + 5 * o.u, z: -30, soft: 22, dark: 0.34 });
  on.shadow({ ...flat, y: o.y + 4 * o.u, x: o.x + 1.5 * o.u, z: -26, soft: 6, dark: 0.4 });
  on.gear(o);
  on.star({ ...o, off: [10 * Math.cos(o.rot), 10 * Math.sin(o.rot)], rot: star, grow: 1 + pulse * 0.22, z: 0, paint: PEARL, spark: 0.3 + pulse });
}

const DARK = [[0.24, 0.255, 0.27], [0.07, 0.078, 0.086]], PALE = [[0.92, 0.94, 0.955], [0.66, 0.7, 0.735]];
const COAT = [DARK, RUST, PALE, RUST, DARK, PALE], LEAN = 1.02;
const clamp = (x) => Math.min(1, Math.max(0, x)), mix = (a, b, t) => a + (b - a) * t, ease = (t) => t * t * (3 - 2 * t);
/** Six gears on one axis, `q` from together to apart. */
export function tower(on, { x, y, u, q }, each) {
  const step = mix(27, 74, ease(q)), base = { x, y, u, tilt: [LEAN, 0], far: 2600 };
  for (let i = 5; i >= 0; i--) {
    const z = (2.5 - i) * step, late = ease(clamp(q * 1.5 - (5 - i) * 0.1)), rot = Math.PI + (1 - late) * (i % 2 ? 1.5 : -1.5) * (1 - q * 0.2);
    on.gear({ ...base, rot, z, paint: COAT[i], spark: 0.3 }); each?.(i, y - z * Math.sin(LEAN) * u);
  }
  on.star({ ...base, z: 2.5 * step + 22 + q * 20, rot: 0, paint: [[1, 0.99, 0.95], [0.9, 0.86, 0.8]], spark: 0.4 });
}

const COG = { steel: [[0.88, 0.9, 0.92], [0.57, 0.61, 0.65]], iron: [[0.5, 0.53, 0.56], [0.3, 0.325, 0.35]], rust: RUST, mark: RUST };
/** One gear lying flat, `mark` with the star of the logo, for the stacks of the scene that compares sizes. Without perspective, so
    that every gear of a stack can be the same picture. `cogs` in build.py knows its measures too. */
export function cog(on, { x, y, u }, coat, turn) {
  const o = { x, y, u, tilt: [LEAN, 0], far: 1e6, spark: 0.3 };
  on.gear({ ...o, rot: turn, paint: COG[coat] });
  if (coat === 'mark') on.star({ ...o, off: [10, 0], rot: 0, z: 0, paint: PEARL });
}
