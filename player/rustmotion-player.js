// rustmotion web player: plays a composition compiled to WebAssembly in a <canvas>.
// Like @remotion/player, but the frames are drawn by your Rust code running in the browser.
//
//   import { RustmotionPlayer } from './rustmotion-player.js';
//   const player = await RustmotionPlayer.create({
//     wasm: 'my_video.wasm', canvas: document.querySelector('canvas'),
//     fonts: ['Inter.ttf'], controls: document.querySelector('#controls'),
//     autoplay: true, loop: true, scale: 1, audioBase: './',
//   });
//   player.pause(); player.seek(30); player.setProp('title', 'Hi');

export class RustmotionPlayer {
  static async create(opts) {
    const p = new RustmotionPlayer(opts);
    await p._init();
    return p;
  }

  constructor(opts) {
    this.opts = { scale: 1, loop: true, autoplay: false, fonts: [], audioBase: '', ...opts };
    this.canvas = this.opts.canvas;
    this.ctx2d = this.canvas.getContext('2d');
    this.frame = 0;
    this.playing = false;
    this.muted = false;
    this.listeners = {};
    this.audios = [];
  }

  async _init() {
    const src = this.opts.wasm;
    const res = typeof src === 'string' ? fetch(src) : src;
    const { instance } = await (WebAssembly.instantiateStreaming && typeof src === 'string'
      ? WebAssembly.instantiateStreaming(res, {})
      : WebAssembly.instantiate(await (await res).arrayBuffer(), {}));
    this.wasm = instance.exports;
    for (const f of this.opts.fonts) {
      const bytes = new Uint8Array(await (await fetch(f)).arrayBuffer());
      const ptr = this._write(bytes);
      this.wasm.rm_add_font(ptr, bytes.length);
      this.wasm.rm_free(ptr, bytes.length);
    }
    this._readInfo();
    if (this.opts.controls) this._buildControls(this.opts.controls);
    this._buildAudio();
    this.render();
    requestAnimationFrame((t) => this._tick(t));
    if (this.opts.autoplay) this.play();
  }

  _write(bytes) {
    const ptr = this.wasm.rm_alloc(bytes.length);
    new Uint8Array(this.wasm.memory.buffer, ptr, bytes.length).set(bytes);
    return ptr;
  }

  _readInfo() {
    const ptr = this.wasm.rm_info(), len = this.wasm.rm_info_len();
    this.info = JSON.parse(new TextDecoder().decode(new Uint8Array(this.wasm.memory.buffer, ptr, len)));
    this.frame = Math.min(this.frame, this.info.duration - 1);
  }

  get duration() { return this.info.duration; }
  get fps() { return this.info.fps; }

  on(event, cb) { (this.listeners[event] ||= []).push(cb); return this; }
  _emit(event, data) { (this.listeners[event] || []).forEach((cb) => cb(data)); }

  /// Draw the current frame.
  render() {
    const ptr = this.wasm.rm_render(this.frame, this.opts.scale);
    const w = this.wasm.rm_frame_width(), h = this.wasm.rm_frame_height();
    if (this.canvas.width !== w || this.canvas.height !== h) { this.canvas.width = w; this.canvas.height = h; }
    const px = new Uint8ClampedArray(this.wasm.memory.buffer, ptr, w * h * 4);
    this.ctx2d.putImageData(new ImageData(px.slice(), w, h), 0, 0);
    this._emit('frame', this.frame);
    this._syncUi();
  }

  play() {
    if (this.frame >= this.duration - 1) this.frame = 0;
    this.playing = true; this.t0 = performance.now(); this.f0 = this.frame;
    this._syncAudio(true); this._emit('play'); this._syncUi();
  }
  pause() { this.playing = false; this._syncAudio(); this._emit('pause'); this._syncUi(); }
  toggle() { this.playing ? this.pause() : this.play(); }
  seek(f) {
    this.frame = Math.max(0, Math.min(this.duration - 1, Math.round(f)));
    this.t0 = performance.now(); this.f0 = this.frame;
    this.render(); this._syncAudio(true);
  }
  setMuted(m) { this.muted = m; this._syncAudio(true); this._syncUi(); }
  setProp(key, value) {
    const enc = new TextEncoder(), k = enc.encode(key), v = enc.encode(String(value));
    const kp = this._write(k), vp = this._write(v);
    this.wasm.rm_set_prop(kp, k.length, vp, v.length);
    this.wasm.rm_free(kp, k.length); this.wasm.rm_free(vp, v.length);
    this._readInfo();
    if (this.ui) this.ui.scrub.max = this.duration - 1;
    this._emit('props', this.info);
    this.render();
  }

  _tick(now) {
    if (this.playing) {
      let f = this.f0 + Math.floor((now - this.t0) / 1000 * this.fps);
      if (f >= this.duration) {
        if (this.opts.loop) { this.f0 = 0; this.t0 = now; f = 0; this.frame = 0; this._syncAudio(true); }
        else { f = this.duration - 1; this.frame = f; this.render(); this.pause(); this._emit('ended'); }
      }
      if (f !== this.frame) { this.frame = f; this.render(); this._syncAudio(); }
    }
    requestAnimationFrame((t) => this._tick(t));
  }

  // ---- audio (tracks added with Composition::audio; paths resolved against audioBase) ----
  _buildAudio() {
    this.audios.forEach((a) => { a.el.pause(); a.el.src = ''; });
    this.audios = this.info.audio.map((t) => {
      const el = new Audio(this.opts.audioBase + t.path);
      el.preload = 'auto'; el.loop = t.loop; el.preservesPitch = true; el.playbackRate = t.rate || 1;
      return { t, el };
    });
  }
  _syncAudio(force) {
    for (const { t, el } of this.audios) {
      const on = this.playing && !this.muted && this.frame >= t.from && this.frame < t.end;
      if (!on) { if (!el.paused) el.pause(); continue; }
      el.volume = Math.max(0, Math.min(1, t.volume));
      let want = t.trimStart + (this.frame - t.from) / this.fps * (t.rate || 1);
      if (t.loop && el.duration) want %= el.duration;
      if (el.paused || force || Math.abs(el.currentTime - want) > 0.25) el.currentTime = want;
      if (el.paused) el.play().catch(() => {});
    }
  }

  // ---- built-in controls ----
  _buildControls(root) {
    root.classList.add('rm-controls');
    root.innerHTML = `
      <button data-act="play" aria-label="Play">▶</button>
      <input type="range" min="0" value="0" data-act="scrub" aria-label="Seek">
      <span data-act="time"></span>
      <button data-act="mute" aria-label="Mute">🔊</button>
      <div data-act="props"></div>`;
    const q = (a) => root.querySelector(`[data-act="${a}"]`);
    this.ui = { play: q('play'), scrub: q('scrub'), time: q('time'), mute: q('mute'), props: q('props') };
    this.ui.scrub.max = this.duration - 1;
    this.ui.play.onclick = () => this.toggle();
    this.ui.mute.onclick = () => this.setMuted(!this.muted);
    this.ui.scrub.oninput = (e) => this.seek(+e.target.value);
    this.canvas.addEventListener('click', () => this.toggle());
    for (const s of this.info.schema) {
      const label = document.createElement('label');
      label.textContent = s.key + ' ';
      let input;
      if (s.kind === 'select') {
        input = document.createElement('select');
        for (const o of s.options) input.add(new Option(o, o));
      } else {
        input = document.createElement('input');
        input.type = { number: 'number', color: 'color', bool: 'checkbox' }[s.kind] || 'text';
        if (s.kind === 'number') { if (s.min != null) input.min = s.min; if (s.max != null) input.max = s.max; input.step = s.step; }
      }
      if (s.kind === 'bool') input.checked = ['true', '1', 'yes'].includes(s.value); else input.value = s.value;
      input.oninput = () => this.setProp(s.key, s.kind === 'bool' ? input.checked : input.value);
      label.appendChild(input);
      this.ui.props.appendChild(label);
    }
    this._syncUi();
  }
  _syncUi() {
    if (!this.ui) return;
    const fmt = (f) => { const s = f / this.fps; return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, '0')}`; };
    this.ui.play.textContent = this.playing ? '⏸' : '▶';
    this.ui.mute.textContent = this.muted ? '🔇' : '🔊';
    this.ui.scrub.value = this.frame;
    this.ui.time.textContent = `${fmt(this.frame)} / ${fmt(this.duration)}`;
  }
}
