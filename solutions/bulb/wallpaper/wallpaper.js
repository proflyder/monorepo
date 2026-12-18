(() => {
  const orb = document.getElementById("orb");
  const spillCanvas = document.getElementById("spill");
  const wave = document.getElementById("wave");
  const context = wave.getContext("2d");
  const theme = document.getElementById("theme");
  const themeLabel = document.getElementById("theme-label");
  const copy = document.querySelector(".copy");
  const song = document.querySelector(".song");
  const artistLine = document.querySelector(".artist");
  const diag = document.getElementById("diag");
  if (!context) return;
  const demoLoop = 12;
  const trackLoop = 34;
  const stepMs = 10;
  const maxCatchUp = 12;
  const waveDelayMs = 500;
  const waveFadeMs = 1400;
  const artworkSide = 48;
  const demo = {song: "Too Much", artist: "HONEYMOAN"};
  const registrars = [
    "wallpaperRegisterAudioListener",
    "wallpaperRegisterMediaPropertiesListener",
    "wallpaperRegisterMediaPlaybackListener",
    "wallpaperRegisterMediaTimelineListener",
    "wallpaperRegisterMediaThumbnailListener"
  ];
  const integration = window.wallpaperMediaIntegration || {};
  const playbackStopped = typeof integration.PLAYBACK_STOPPED === "number" ? integration.PLAYBACK_STOPPED : 0;
  const playbackPlaying = typeof integration.PLAYBACK_PLAYING === "number" ? integration.PLAYBACK_PLAYING : 1;
  const playbackPaused = typeof integration.PLAYBACK_PAUSED === "number" ? integration.PLAYBACK_PAUSED : 2;
  const audio = {raw: new Float32Array(64), lastAt: -Infinity, frames: 0, liveTicks: 0};
  const liveBands = new Float32Array(64);
  const timeline = {position: 0, duration: 0, receivedAt: 0, active: false, correction: 0, leadMs: 0, track: null, stopped: false, lastSample: -1};
  const media = {key: "", playing: false, known: false, artwork: "none"};
  const settings = {reflections: true};
  let bulb = null;
  let spill = null;
  let wallpaperMode = false;
  let targetFps = 60;
  let paused = false;
  let animationTime = 0;
  let lastDrawAt = 0;
  let nextTickAt = 0;
  let lastStepAt = 0;
  let waveWidth = 1;
  let waveHeight = 1;
  let waveDpr = 1;
  let resizeId = 0;
  let renderMode = "init";
  let failure = "";
  let diagnosticsOn = false;
  let diagElapsed = 0;
  let frameCount = 0;
  let fpsShown = 0;
  let artworkJob = 0;

  const clamp01 = value => value > 1 ? 1 : value > 0 ? value : 0;
  const flag = raw => raw === true || raw === "true" || raw === 1;
  const cleanText = value => typeof value === "string" ? value.replace(/\s+/g, " ").trim() : "";

  function waveFade(ageMs) {
    if (!Number.isFinite(ageMs) || ageMs <= waveDelayMs) return 1;
    const x = (ageMs - waveDelayMs) / waveFadeMs;
    if (x >= 1) return 0;
    return 1 - x * x * (3 - 2 * x);
  }

  function fail(reason) {
    failure = reason;
    renderMode = "none";
    document.body.classList.remove("gl");
    document.body.dataset.render = renderMode;
    document.body.dataset.failure = reason;
    for (const view of [bulb, spill]) view && view.destroy();
    bulb = null;
    spill = null;
  }

  function fitWave() {
    const rect = wave.getBoundingClientRect();
    waveDpr = Math.min(window.devicePixelRatio || 1, 2);
    waveWidth = Math.max(1, rect.width);
    waveHeight = Math.max(1, rect.height);
    wave.width = Math.round(waveWidth * waveDpr);
    wave.height = Math.round(waveHeight * waveDpr);
  }

  function fitViews() {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    if (bulb) {
      const rect = orb.getBoundingClientRect();
      bulb.resize(Math.max(1, Math.round(rect.width * dpr)), Math.max(1, Math.round(rect.height * dpr)), 1);
    }
    if (spill) spill.resize(Math.max(1, Math.round(window.innerWidth * dpr / 2)), Math.max(1, Math.round(window.innerHeight * dpr / 2)));
  }

  function spillPlace() {
    const rect = orb.getBoundingClientRect();
    const width = Math.max(1, window.innerWidth);
    const height = Math.max(1, window.innerHeight);
    const cx = (rect.left + rect.width / 2) / width * 2 - 1;
    const cy = 1 - (rect.top + rect.height / 2) / height * 2;
    const radius = Math.min(rect.width, rect.height) * .337 / height * 2;
    return [cx, cy, radius, width / height];
  }

  function trackKey(title, artist, album) {
    return [title, artist, album].join("|");
  }

  function applyTrack() {
    if (bulb) bulb.setTrackInfo(media.key, media.playing || !media.known);
  }

  function clearMedia() {
    song.textContent = "";
    artistLine.textContent = "";
    artistLine.hidden = true;
    copy.setAttribute("aria-hidden", "true");
    document.body.classList.remove("has-media");
    timeline.track = null;
    timeline.active = false;
    media.key = "";
    media.artwork = "none";
    applyTrack();
  }

  function onMedia(properties) {
    const title = cleanText(properties && properties.title);
    const artist = cleanText(properties && properties.artist);
    const album = cleanText(properties && properties.albumTitle);
    if (!title && !artist) {
      clearMedia();
      return;
    }
    const key = trackKey(title, artist, album);
    if (timeline.track !== null && timeline.track !== key) timeline.active = false;
    timeline.track = key;
    song.textContent = title || artist;
    artistLine.textContent = title ? artist : "";
    artistLine.hidden = !title || !artist;
    copy.setAttribute("aria-hidden", "false");
    document.body.classList.add("has-media");
    if (key !== media.key) {
      media.key = key;
      media.artwork = "fallback";
      applyTrack();
    }
  }

  function onThumbnail(event) {
    const source = event && typeof event.thumbnail === "string" ? event.thumbnail : "";
    if (!source.startsWith("data:image/")) return;
    const job = ++artworkJob;
    const image = new Image();
    image.onload = () => {
      if (job !== artworkJob || !bulb) return;
      const canvas = document.createElement("canvas");
      canvas.width = artworkSide;
      canvas.height = artworkSide;
      const ctx = canvas.getContext("2d", {willReadFrequently: true});
      if (!ctx) return;
      ctx.drawImage(image, 0, 0, artworkSide, artworkSide);
      const pixels = ctx.getImageData(0, 0, artworkSide, artworkSide).data;
      media.artwork = bulb.setArtwork(pixels, artworkSide, artworkSide) ? "cover" : "fallback";
    };
    image.src = source;
  }

  function timelinePosition(now) {
    if (!timeline.active || !(timeline.duration > 0)) return 0;
    let position = timeline.position;
    if (media.known && media.playing) {
      const elapsed = Math.max(0, (now - timeline.receivedAt) / 1000);
      const limit = elapsed * .25;
      position += elapsed + Math.max(-limit, Math.min(limit, timeline.correction));
    }
    return Math.max(0, Math.min(timeline.duration, position));
  }

  function timelineProgress(now) {
    if (!timeline.active || !(timeline.duration > 0)) return null;
    return clamp01((timelinePosition(now) + timeline.leadMs / 1000) / timeline.duration);
  }

  function onPlayback(event) {
    const state = event && typeof event === "object" ? event.state : undefined;
    const now = performance.now();
    const playing = state === playbackPlaying || state === "playing";
    const pausedState = state === playbackPaused || state === "paused";
    const stopped = state === playbackStopped || state === "stopped";
    if (!playing && !pausedState && !stopped) return;
    timeline.stopped = stopped;
    if (pausedState && timeline.active) timeline.position = timelinePosition(now);
    if (!playing) timeline.correction = 0;
    if (!playing || !media.playing) timeline.receivedAt = now;
    if (stopped) Object.assign(timeline, {position: 0, duration: 0, active: false});
    document.body.classList.toggle("media-stopped", stopped);
    media.playing = playing;
    media.known = true;
    applyTrack();
  }

  function onTimeline(event) {
    const position = Number(event && event.position);
    const duration = Number(event && event.duration);
    const now = performance.now();
    if (timeline.stopped || !Number.isFinite(duration) || duration <= 0 || !Number.isFinite(position)) {
      timeline.active = false;
      return;
    }
    const sample = Math.max(0, Math.min(duration, position));
    const current = timelinePosition(now);
    const error = sample - current;
    const continuous = timeline.active && duration === timeline.duration &&
      (media.playing ? error >= -1.4 && error <= .6 : sample === timeline.lastSample || sample === Math.floor(current));
    timeline.position = continuous ? current : sample;
    timeline.correction = continuous && media.playing
      ? Math.max(error, Math.min(0, error + (Number.isInteger(sample) ? 1 : 0)))
      : 0;
    timeline.lastSample = sample;
    timeline.duration = duration;
    timeline.receivedAt = now;
    timeline.active = true;
  }

  function onAudio(input) {
    if (!input || typeof input.length !== "number" || input.length < 128) return;
    for (let i = 0; i < 64; i++) {
      const left = Number(input[i]);
      const right = Number(input[64 + i]);
      const l = Number.isFinite(left) && left > 0 ? left : 0;
      const r = Number.isFinite(right) && right > 0 ? right : 0;
      audio.raw[i] = Math.sqrt((l * l + r * r) * .5);
    }
    audio.lastAt = performance.now();
    audio.frames += 1;
    if (bulb && !paused) bulb.pushSpectrum(input);
  }

  function updateLiveBands(fade) {
    for (let i = 0; i < 64; i++) {
      const target = clamp01(audio.raw[i] / (1 + audio.raw[i]) * fade);
      liveBands[i] += (target - liveBands[i]) * (target > liveBands[i] ? .42 : .11);
    }
  }

  function tick() {
    if (paused || !bulb) return;
    const now = performance.now();
    if (nextTickAt === 0 || now - nextTickAt > 250) nextTickAt = now;
    let steps = 0;
    while (nextTickAt <= now && steps < maxCatchUp) {
      if (bulb.step()) audio.liveTicks += 1;
      updateLiveBands(waveFade(now - audio.lastAt));
      lastStepAt = now;
      nextTickAt += stepMs;
      steps += 1;
    }
    if (nextTickAt < now) nextTickAt = now;
  }

  function rgba(colors, index, alpha) {
    const i = index * 3;
    return `rgba(${Math.round(colors[i] * 255)},${Math.round(colors[i + 1] * 255)},${Math.round(colors[i + 2] * 255)},${alpha})`;
  }

  function drawWave(t, progress, live, colors) {
    const width = waveWidth;
    const height = waveHeight;
    if (width < 2 || height < 2) return;
    context.setTransform(waveDpr, 0, 0, waveDpr, 0, 0);
    context.clearRect(0, 0, width, height);
    const left = 3;
    const right = width - 3;
    const span = right - left;
    const graphHeight = height * .62;
    const middle = graphHeight * .5;
    const maxHalf = graphHeight * .48;
    const lineY = height * .84;
    const bars = live ? Math.max(64, Math.min(160, Math.round(span / 6.2))) : Math.max(90, Math.round(span / 5.4));
    const path = new Path2D();
    for (let i = 0; i < bars; i++) {
      const s = Math.abs(i / (bars - 1) * 2 - 1);
      let half;
      if (live) {
        const position = i / (bars - 1) * 63;
        const low = Math.floor(position);
        const mix = position - low;
        const band = liveBands[low] * (1 - mix) + liveBands[Math.min(63, low + 1)] * mix;
        half = Math.max(.4, maxHalf * Math.pow(Math.max(0, 1 - s * s), 1.05) * Math.min(1, Math.pow(Math.max(0, band), .56) * 1.5));
      } else {
        const carrier = .54 + .46 * Math.sin(s * 12.4 - t * 2.08);
        const second = .5 + .5 * Math.sin(s * 23.2 - t * 1.36 + 1.1);
        const swell = .72 + .28 * Math.sin(t * .62 + s * 2.4);
        half = Math.max(.45, maxHalf * Math.pow(Math.max(0, 1 - s * s), 1.45) * swell * (.2 + .8 * Math.pow(carrier * .62 + second * .38, 1.55)));
      }
      const x = left + span * i / (bars - 1);
      path.moveTo(x, middle - half);
      path.lineTo(x, middle + half);
    }
    const gradient = context.createLinearGradient(left, 0, right, 0);
    gradient.addColorStop(0, rgba(colors, 0, 1));
    gradient.addColorStop(.34, rgba(colors, 2, 1));
    gradient.addColorStop(.66, rgba(colors, 1, 1));
    gradient.addColorStop(1, rgba(colors, 0, 1));
    const glow = rgba(colors, 2, 1);
    const hasProgress = typeof progress === "number" && Number.isFinite(progress);
    const headX = hasProgress ? left + span * clamp01(progress) : 0;
    context.lineCap = "round";
    context.lineWidth = Math.max(1.6, Math.min(2.4, span / 440));
    context.strokeStyle = gradient;
    if (!hasProgress) {
      context.save();
      context.globalAlpha = .97;
      context.shadowColor = glow;
      context.shadowBlur = 13;
      context.stroke(path);
      context.restore();
      return;
    }
    context.save();
    context.globalAlpha = .38;
    context.stroke(path);
    context.restore();
    context.save();
    context.beginPath();
    context.rect(0, 0, headX + context.lineWidth, height);
    context.clip();
    context.shadowColor = glow;
    context.shadowBlur = 16;
    context.stroke(path);
    context.restore();
    context.save();
    context.lineWidth = .8;
    context.strokeStyle = "rgba(255,255,255,.26)";
    context.beginPath();
    context.moveTo(left, lineY);
    context.lineTo(right, lineY);
    context.stroke();
    context.restore();
    if (progress > .0005) {
      context.save();
      context.beginPath();
      context.rect(0, 0, headX, height);
      context.clip();
      context.lineWidth = 1.5;
      context.strokeStyle = gradient;
      context.shadowColor = glow;
      context.shadowBlur = 10;
      context.beginPath();
      context.moveTo(left, lineY);
      context.lineTo(right, lineY);
      context.stroke();
      context.restore();
    }
    context.save();
    context.shadowColor = glow;
    context.shadowBlur = 15;
    context.fillStyle = "#ffffff";
    context.beginPath();
    context.arc(headX, lineY, Math.max(2, Math.min(2.9, span / 390)), 0, Math.PI * 2);
    context.fill();
    context.restore();
  }

  function updateDiagnostics(elapsed) {
    diagElapsed += elapsed;
    frameCount += 1;
    if (diagElapsed < .5) return;
    fpsShown = frameCount / diagElapsed;
    diagElapsed = 0;
    frameCount = 0;
    const u = bulb && bulb.u;
    const lines = [
      `render: ${renderMode}${failure ? " (" + failure + ")" : ""}`,
      `fps: ${fpsShown.toFixed(1)} / ${targetFps}`,
      `bands: ${audio.frames}  live ticks: ${audio.liveTicks}`,
      `agc gain: ${bulb ? bulb.wasm.gain().toFixed(2) : "-"}`,
      `drive: ${u ? bulb.activity.toFixed(3) : "-"}  size: ${u ? u[44].toFixed(3) : "-"}`,
      `palette: ${media.artwork}  reflections: ${settings.reflections ? "on" : "off"}`
    ];
    diag.textContent = lines.join("\n");
    document.body.dataset.ticks = String(audio.liveTicks);
  }

  function frame(now) {
    requestAnimationFrame(frame);
    if (paused) return;
    let elapsed = 0;
    if (lastDrawAt === 0) {
      lastDrawAt = now;
    } else {
      const since = now - lastDrawAt;
      if (since < 1000 / targetFps - .5) return;
      elapsed = Math.min(Math.max(0, since) / 1000, .25);
      lastDrawAt = now;
      animationTime += elapsed;
    }
    let colors = [.27, .94, .9, .8, .56, 1, .41, .25, 1];
    if (bulb) {
      if (bulb.gl.isContextLost()) {
        fail("context-lost");
      } else {
        if (wallpaperMode && bulb.live) bulb.renderLive(Math.max(0, Math.min(1, (now - lastStepAt) / stepMs)));
        if (!wallpaperMode) bulb.render(animationTime % demoLoop);
        colors = bulb.currentPalette();
        if (spill && settings.reflections) spill.draw(bulb, spillPlace());
      }
    }
    const progress = wallpaperMode ? timelineProgress(now) : (animationTime % trackLoop) / trackLoop;
    drawWave(animationTime, progress, wallpaperMode, colors);
    if (window.bulbHud) window.bulbHud.palette(colors, now);
    if (diagnosticsOn) updateDiagnostics(elapsed);
  }

  function resizeAll() {
    cancelAnimationFrame(resizeId);
    resizeId = requestAnimationFrame(() => {
      fitWave();
      fitViews();
    });
  }

  function startDemo() {
    document.body.classList.add("demo");
    document.title = `${demo.song} — ${demo.artist}`;
    song.textContent = demo.song;
    artistLine.textContent = demo.artist;
    artistLine.hidden = false;
    copy.setAttribute("aria-hidden", "false");
    media.key = trackKey(demo.song, demo.artist, "");
  }

  function register() {
    const available = registrars.filter(name => typeof window[name] === "function");
    if (!available.length) {
      startDemo();
      return;
    }
    wallpaperMode = true;
    targetFps = 30;
    document.body.classList.add("wallpaper");
    const listeners = [onAudio, onMedia, onPlayback, onTimeline, onThumbnail];
    registrars.forEach((name, i) => typeof window[name] === "function" && window[name](listeners[i]));
    setInterval(tick, stepMs);
  }

  function setBlackBackground(on) {
    document.body.classList.toggle("black", on);
    themeLabel.textContent = on ? "Цветной фон" : "Чёрный фон";
    theme.setAttribute("aria-pressed", String(on));
  }

  function setReflections(on) {
    settings.reflections = on;
    document.body.classList.toggle("reflections", on);
    if (bulb) bulb.settings.reflections = on ? 1 : 0;
  }

  function setPaused(value) {
    const next = Boolean(value);
    if (paused === next) return;
    paused = next;
    if (window.bulbHud) window.bulbHud.setPaused(next);
    lastDrawAt = 0;
    nextTickAt = 0;
  }

  function setDiagnostics(on) {
    diagnosticsOn = on;
    document.body.classList.toggle("diagnostics", on);
    diag.hidden = !on;
    if (!on) diag.textContent = "";
  }

  function decode(raw) {
    const text = atob(raw);
    const bytes = new Uint8Array(text.length);
    for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
    return bytes;
  }

  async function init() {
    if (!("WebGL2RenderingContext" in window)) {
      fail("webgl-unavailable");
      return;
    }
    const module = await WebAssembly.compile(decode(ASSETS.wasm)).catch(() => null);
    if (!module) {
      fail("wasm-failed");
      return;
    }
    const views = (() => {
      const view = new Bulb(orb, module, ASSETS.vert, ASSETS.frag);
      return {view, light: new Spill(spillCanvas, ASSETS.spillVert, ASSETS.spillFrag)};
    });
    const made = await Promise.resolve().then(views).catch(error => ({error}));
    if (made.error) {
      fail("webgl-init-failed");
      return;
    }
    bulb = made.view;
    spill = made.light;
    Object.assign(bulb.settings, {glow: 1.08, clarity: .43, reflections: settings.reflections ? 1 : 0});
    applyTrack();
    renderMode = "webgl";
    document.body.classList.add("gl");
    document.body.dataset.render = renderMode;
    fitViews();
  }

  window.wallpaperPropertyListener = {
    applyGeneralProperties(properties) {
      if (!properties) return;
      const fps = Number(properties.fps);
      if (Number.isFinite(fps) && fps > 0) targetFps = Math.max(1, Math.min(240, fps));
    },
    setPaused,
    applyUserProperties(properties) {
      if (!properties) return;
      if (properties.progressleadms) timeline.leadMs = Math.max(0, Math.min(3000, Number(properties.progressleadms.value) || 0));
      if (properties.blackbackground) setBlackBackground(flag(properties.blackbackground.value));
      if (properties.diagnostics) setDiagnostics(flag(properties.diagnostics.value));
      if (properties.reflections) setReflections(flag(properties.reflections.value));
      if (window.bulbHud) window.bulbHud.apply(properties);
    }
  };

  orb.addEventListener("webglcontextlost", event => {
    event.preventDefault();
    fail("context-lost");
  });
  orb.addEventListener("webglcontextrestored", init);
  theme.addEventListener("click", () => setBlackBackground(!document.body.classList.contains("black")));
  window.addEventListener("resize", resizeAll);

  setReflections(true);
  register();
  fitWave();
  requestAnimationFrame(frame);
  init();
})();
