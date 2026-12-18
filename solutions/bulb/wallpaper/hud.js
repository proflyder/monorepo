(() => {
  const pollMs = 20000;
  const lostAfterMs = 65000;
  const requestTimeoutMs = 8000;
  const glitchMs = 700;
  const corners = ["tl", "tr", "bl", "br"];
  const mirror = {tl: "tr", tr: "tl", bl: "br", br: "bl"};
  const words = {ok: "NOMINAL", warning: "DEGRADED", critical: "CRITICAL", unknown: "NO DATA", lost: "LINK LOST"};
  const rank = {ok: 0, unknown: 1, warning: 2, critical: 3};
  const svgNs = "http://www.w3.org/2000/svg";

  const config = {hud: true, clock: true, weather: true, hudCorner: "tr", clockCorner: "auto", server: "", token: "", place: "", scale: 100, opacity: 85};
  const state = {data: null, okAt: 0, failed: false, status: "", timer: 0, clockTimer: 0, paused: false, inFlight: null, generation: 0};

  const hud = document.getElementById("hud");
  const clock = document.getElementById("clock");
  const timeLine = clock.querySelector(".clock-time");
  const dateLine = clock.querySelector(".clock-date");
  const weatherBox = clock.querySelector(".weather");

  const timeFormat = new Intl.DateTimeFormat("ru-RU", {hour: "2-digit", minute: "2-digit", hourCycle: "h23"});
  const dateFormat = new Intl.DateTimeFormat("ru-RU", {weekday: "long", day: "numeric", month: "long"});
  const weekdayFormat = new Intl.DateTimeFormat("ru-RU", {weekday: "short"});
  const gib = 1024 ** 3;

  const worst = levels => levels.reduce((a, b) => (rank[b] ?? 1) > (rank[a] ?? 1) ? b : a, "ok");
  const pct = value => typeof value === "number" ? String(Math.round(value * 100)).padStart(2, "0") : "--";
  const degrees = value => typeof value === "number" ? `${value < 0 ? "\u2212" : ""}${Math.abs(Math.round(value))}\u00b0` : "--";

  const percent = value => typeof value === "number" ? `${Math.round(value * 100)}%` : "--";
  const celsius = value => typeof value === "number" ? `${Math.round(value)}\u00b0C` : "";
  const trim = (value, digits) => value.toFixed(digits).replace(/\.0+$/, "");

  function memory(used, total) {
    if (typeof used !== "number" || typeof total !== "number") return "";
    return `${trim(used / gib, 1)} / ${trim(total / gib, total / gib < 10 ? 1 : 0)} GB`;
  }

  function size(bytes) {
    if (bytes >= 1e12) return `${trim(bytes / 1e12, bytes >= 1e13 ? 0 : 1)} TB`;
    return `${Math.round(bytes / 1e9)} GB`;
  }

  function disk(used, total) {
    if (typeof used !== "number" || typeof total !== "number") return "";
    return `${size(Math.max(0, total - used))} free / ${size(total)}`;
  }

  function element(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function svg(tag, attributes) {
    const node = document.createElementNS(svgNs, tag);
    for (const [key, value] of Object.entries(attributes || {})) node.setAttribute(key, String(value));
    return node;
  }

  function age(seconds) {
    if (typeof seconds !== "number") return "--";
    if (seconds < 3600) return `${Math.max(1, Math.round(seconds / 60))}M`;
    if (seconds < 172800) return `${Math.round(seconds / 3600)}H`;
    return `${Math.round(seconds / 86400)}D`;
  }

  function short(text, limit) {
    return text.length > limit ? text.slice(0, limit - 1) + "\u2026" : text;
  }

  function sections(data) {
    const hosts = Array.isArray(data.hosts) ? data.hosts : [];
    return [
      ["HOST", hosts.length ? worst(hosts.map(host => host.status)) : "unknown"],
      ["K8S", data.k8s ? data.k8s.status : "unknown"],
      ["FLUX", data.flux ? data.flux.status : "unknown"],
      ["ALRT", data.alerts ? data.alerts.status : "unknown"],
      ["BKP", data.backup ? data.backup.status : "unknown"],
      ["VPN", data.vpn ? data.vpn.status : "unknown"],
      ["STN", data.station ? data.station.status : "unknown"]
    ];
  }

  function problems(data) {
    const lines = [];
    const add = (level, tag, text) => lines.push({level, tag, text});
    for (const host of data.hosts || []) {
      if (host.status === "ok" || host.status === "unknown") continue;
      const why = !host.up ? "DOWN" : host.temp >= 75 ? `${degrees(host.temp)} HOT` : host.disk >= .9 ? `DSK ${pct(host.disk)}%` : host.mem >= .9 ? `MEM ${pct(host.mem)}%` : "DEGRADED";
      add(host.status, "HOST", `${short(host.id, 12)} ${why}`);
    }
    const k8s = data.k8s || {};
    if (k8s.status === "warning" || k8s.status === "critical") {
      add(k8s.status, "K8S", `${k8s.notReady}/${k8s.pods} NOT READY`);
      for (const pod of (k8s.problems || []).slice(0, 2)) add(k8s.status, "", short(pod, 30));
    }
    const flux = data.flux || {};
    if (flux.status === "warning" || flux.status === "critical") {
      add(flux.status, "FLUX", `${(flux.names || []).slice(0, 2).join(" ")} ${flux.notReady > 1 ? `+${flux.notReady} ` : ""}NOT READY`.trim());
    }
    const alerts = data.alerts || {};
    if (alerts.count > 0) {
      for (const alert of (alerts.items || []).slice(0, 3)) {
        add(alert.severity === "critical" ? "critical" : "warning", "ALRT", `${short(alert.name, 22)} ${alert.severity === "critical" ? "CRIT" : "WARN"}`);
      }
      if (alerts.count > 3) add(alerts.status, "", `+${alerts.count - 3} MORE`);
    }
    const backup = data.backup || {};
    if (backup.status === "warning" || backup.status === "critical") add(backup.status, "BKP", `LAST ${age(backup.ageSeconds)} AGO`);
    if (data.vpn && data.vpn.status === "critical") add("critical", "VPN", "TUNNEL DOWN");
    const station = data.station || {};
    if (station.up === false) add("critical", "STN", "OFFLINE");
    else if (station.motion === false) add("warning", "STN", "MOTION LOST");
    return lines.slice(0, 8);
  }

  function meter(grid, label, value, text) {
    const bar = element("span", "meter-bar");
    const fill = element("span", "meter-fill");
    fill.style.transform = `scaleX(${typeof value === "number" ? Math.max(.02, Math.min(1, value)) : 0})`;
    if (typeof value === "number" && value >= .9) fill.classList.add("hot");
    bar.append(fill);
    grid.append(element("span", "meter-label", label), bar, element("span", "meter-value", text));
  }

  function resources(host) {
    const box = element("div", "res");
    const head = element("div", "res-head");
    head.append(element("span", "res-name", short(host.id, 14)), element("span", "res-temp", celsius(host.temp)));
    const grid = element("div", "res-grid");
    meter(grid, "CPU", host.cpu, percent(host.cpu));
    if (typeof host.mem === "number") meter(grid, "MEM", host.mem, memory(host.memUsed, host.memTotal) || percent(host.mem));
    if (typeof host.disk === "number") meter(grid, "DSK", host.disk, disk(host.diskUsed, host.diskTotal) || percent(host.disk));
    box.append(head, grid);
    return box;
  }

  function renderHud(now) {
    const data = state.data;
    const lost = state.failed && (!data || now - state.okAt > lostAfterMs);
    const status = lost ? "lost" : data ? data.status || "unknown" : "unknown";
    hud.replaceChildren();
    hud.dataset.status = status;
    const head = element("div", "hud-head");
    head.append(element("span", "hud-mark", "\u25e2"), element("span", "hud-title", "HOME//GRID"), element("span", "led"), element("span", "hud-word", words[status] || words.unknown));
    hud.append(head);
    if (!data) {
      hud.append(element("div", "hud-line dim", config.token.trim() && endpoint() ? (state.failed ? "NO UPLINK \u00b7 RETRY 20S" : "AWAITING UPLINK") : "SET SERVER URL AND TOKEN"));
      return status;
    }
    const tags = element("div", "hud-tags");
    for (const [name, level] of sections(data)) {
      const tag = element("span", "tag", name);
      tag.dataset.level = level;
      tags.append(tag);
    }
    hud.append(tags);
    const shown = (data.hosts || []).filter(item => item.up !== false && (item.kind === "host" || item.kind === "vm" && /k3s/i.test(item.id)));
    if (shown.length) {
      const block = element("div", "hud-res");
      for (const item of shown.slice(0, 3)) block.append(resources(item));
      hud.append(block);
    }
    const issues = lost ? [] : problems(data);
    if (issues.length) {
      const list = element("div", "hud-issues");
      for (const issue of issues) {
        const row = element("div", "issue");
        row.dataset.level = issue.level;
        row.append(element("span", "issue-tag", issue.tag), element("span", "issue-text", issue.text));
        list.append(row);
      }
      hud.append(list);
    }
    const station = data.station || {};
    const info = [station.version, station.wakeModel, data.backup && typeof data.backup.ageSeconds === "number" ? `BKP ${age(data.backup.ageSeconds)}` : ""].filter(Boolean).join(" \u00b7 ");
    if (info) hud.append(element("div", "hud-line dim", info));
    const stamp = lost ? `LAST SYNC ${state.okAt ? age((now - state.okAt) / 1000) : "--"} AGO` : `SYNC ${new Date(state.okAt).toTimeString().slice(0, 8)}`;
    hud.append(element("div", "hud-line stamp", stamp));
    return status;
  }

  function cloud(group, x, y, scale) {
    group.append(svg("path", {d: `M${x - 9 * scale} ${y + 5 * scale}h${18 * scale}a${5 * scale} ${5 * scale} 0 0 0 0-${10 * scale}a${7 * scale} ${7 * scale} 0 0 0-${13 * scale}-${2 * scale}a${5 * scale} ${5 * scale} 0 0 0-${5 * scale} ${12 * scale}z`}));
  }

  function icon(condition, day) {
    const root = svg("svg", {viewBox: "0 0 48 48", class: "wx-icon", "aria-hidden": "true"});
    const g = svg("g", {fill: "none", "stroke-linecap": "round", "stroke-linejoin": "round"});
    root.append(g);
    const sky = (x, y, r) => {
      if (day) {
        g.append(svg("circle", {cx: x, cy: y, r}));
        for (let i = 0; i < 8; i++) {
          const a = i * Math.PI / 4;
          g.append(svg("line", {x1: x + Math.cos(a) * (r + 3), y1: y + Math.sin(a) * (r + 3), x2: x + Math.cos(a) * (r + 6), y2: y + Math.sin(a) * (r + 6)}));
        }
      } else {
        g.append(svg("path", {d: `M${x + r * .3} ${y - r}a${r} ${r} 0 1 0 ${r * .9} ${r * 1.5}a${r * .8} ${r * .8} 0 0 1-${r * .9}-${r * 1.5}z`}));
      }
    };
    if (condition === "clear") sky(24, 24, 8);
    else if (condition === "partly") {
      sky(17, 17, 6);
      cloud(g, 27, 27, 1.05);
    } else cloud(g, 24, condition === "cloudy" ? 24 : 20, 1.2);
    if (condition === "rain" || condition === "drizzle") {
      const count = condition === "rain" ? 4 : 3;
      for (let i = 0; i < count; i++) g.append(svg("line", {x1: 15 + i * 6, y1: 31, x2: 13 + i * 6, y2: condition === "rain" ? 38 : 35}));
    }
    if (condition === "snow") for (let i = 0; i < 3; i++) g.append(svg("path", {d: `M${16 + i * 8} 33v5M${13.8 + i * 8} 34.5l4.4 2M${13.8 + i * 8} 36.5l4.4-2`}));
    if (condition === "storm") g.append(svg("path", {d: "M25 28l-5 7h6l-4 7"}));
    if (condition === "fog") for (let i = 0; i < 3; i++) g.append(svg("line", {x1: 10 + i * 2, y1: 32 + i * 4, x2: 38 - i * 2, y2: 32 + i * 4}));
    return root;
  }

  function trend(next) {
    const box = element("div", "wx-trend");
    if (!Array.isArray(next) || next.length < 2) return box;
    const temps = next.map(hour => hour.temp);
    const low = Math.min(...temps);
    const span = Math.max(1, Math.max(...temps) - low);
    const width = 200;
    const step = width / (next.length - 1);
    const y = temp => 20 - (temp - low) / span * 14;
    const chart = svg("svg", {viewBox: `-4 0 ${width + 8} 26`, class: "wx-spark", "aria-hidden": "true"});
    chart.append(svg("polyline", {points: next.map((hour, i) => `${(i * step).toFixed(1)},${y(hour.temp).toFixed(1)}`).join(" "), fill: "none"}));
    next.forEach((hour, i) => chart.append(svg("circle", {cx: (i * step).toFixed(1), cy: y(hour.temp).toFixed(1), r: 1.6})));
    const labels = element("div", "wx-hours");
    for (const hour of next) {
      const cell = element("span", "", hour.time || `${String(hour.hour).padStart(2, "0")}:00`);
      cell.append(element("b", "", degrees(hour.temp)));
      labels.append(cell);
    }
    box.append(chart, labels);
    return box;
  }

  function range(day) {
    const node = element("span", "wx-range", degrees(day.max));
    node.append(element("i", "", degrees(day.min)));
    return node;
  }

  function days(list) {
    const row = element("div", "wx-days");
    for (const day of (Array.isArray(list) ? list : []).slice(0, 3)) {
      const date = new Date(`${day.date}T12:00:00`);
      const cell = element("div", "wx-day");
      cell.append(element("span", "wx-dow", Number.isNaN(date.getTime()) ? "--" : weekdayFormat.format(date).replace(".", "")), icon(day.condition, true), range(day));
      row.append(cell);
    }
    return row;
  }

  function renderWeather() {
    const weather = state.data && state.data.weather;
    weatherBox.replaceChildren();
    weatherBox.hidden = !config.weather || !weather;
    if (weatherBox.hidden) return;
    const now = element("div", "wx-now");
    now.append(icon(weather.condition, weather.day !== false));
    const numbers = element("div", "wx-numbers");
    numbers.append(element("span", "wx-temp", degrees(weather.temp)), element("span", "wx-feels", `ощущается ${degrees(weather.feels)}`));
    if (weather.place) numbers.append(element("span", "wx-place", weather.place));
    now.append(numbers);
    weatherBox.append(now, trend(weather.next));
    if (Array.isArray(weather.days) && weather.days.length) weatherBox.append(days(weather.days));
  }

  function renderClock() {
    clearTimeout(state.clockTimer);
    if (!config.clock || state.paused) return;
    const now = new Date();
    timeLine.textContent = timeFormat.format(now);
    dateLine.textContent = dateFormat.format(now);
    state.clockTimer = setTimeout(renderClock, 60000 - now.getSeconds() * 1000 - now.getMilliseconds() + 30);
  }

  function glitch(status) {
    if (state.status && state.status !== status) {
      hud.classList.remove("glitch");
      void hud.offsetWidth;
      hud.classList.add("glitch");
      setTimeout(() => hud.classList.remove("glitch"), glitchMs);
    }
    state.status = status;
  }

  function render() {
    const now = Date.now();
    if (config.hud) glitch(renderHud(now));
    renderWeather();
  }

  function query() {
    const place = config.place.trim();
    if (!config.weather || !place) return "";
    const point = place.match(/^\s*(-?\d{1,2}(?:\.\d+)?)\s*[,;]\s*(-?\d{1,3}(?:\.\d+)?)\s*$/);
    if (point) return `?lat=${encodeURIComponent(point[1])}&lon=${encodeURIComponent(point[2])}`;
    return `?city=${encodeURIComponent(place)}`;
  }

  function endpoint() {
    const base = config.server.trim().replace(/\/+$/, "");
    if (!/^https:\/\/[^\s/]+/i.test(base)) return "";
    return `${base}/v1/system/hud${query()}`;
  }

  function wanted() {
    return config.hud || config.clock && config.weather;
  }

  async function poll() {
    clearTimeout(state.timer);
    if (state.paused || !wanted()) return;
    state.timer = setTimeout(poll, pollMs);
    const url = endpoint();
    if (!url || !config.token.trim()) {
      state.data = null;
      render();
      return;
    }
    if (state.inFlight) return;
    const generation = state.generation;
    const abort = new AbortController();
    const timeout = setTimeout(() => abort.abort(), requestTimeoutMs);
    state.inFlight = fetch(url, {headers: {authorization: `Bearer ${config.token.trim()}`}, cache: "no-store", credentials: "omit", signal: abort.signal})
      .then(response => response.ok ? response.json() : Promise.reject(response.status))
      .then(data => {
        if (generation !== state.generation || !data || typeof data !== "object") return;
        state.data = data;
        state.okAt = Date.now();
        state.failed = false;
      }, () => {
        if (generation !== state.generation) return;
        state.failed = true;
      })
      .finally(() => {
        clearTimeout(timeout);
        state.inFlight = null;
        render();
      });
  }

  function place() {
    const hudCorner = corners.includes(config.hudCorner) ? config.hudCorner : "tr";
    let clockCorner = corners.includes(config.clockCorner) ? config.clockCorner : mirror[hudCorner];
    if (config.hud && clockCorner === hudCorner) clockCorner = mirror[hudCorner];
    for (const [node, corner] of [[hud, hudCorner], [clock, clockCorner]]) {
      corners.forEach(name => node.classList.toggle("at-" + name, name === corner));
    }
    document.documentElement.style.setProperty("--hud-scale", String(Math.max(.5, Math.min(2, config.scale / 100))));
    document.documentElement.style.setProperty("--hud-opacity", String(Math.max(.2, Math.min(1, config.opacity / 100))));
    hud.hidden = !config.hud;
    clock.hidden = !config.clock;
  }

  function reset() {
    state.generation += 1;
    state.data = null;
    state.okAt = 0;
    state.failed = false;
    state.status = "";
  }

  let lastAccent = "";
  let accentAt = 0;

  window.bulbHud = {
    apply(properties) {
      const value = key => properties[key] && properties[key].value;
      const text = key => typeof value(key) === "string" ? value(key) : "";
      const flag = key => value(key) === true || value(key) === "true" || value(key) === 1;
      let refetch = false;
      if (properties.hud) config.hud = flag("hud");
      if (properties.clock) config.clock = flag("clock");
      if (properties.weather) {
        config.weather = flag("weather");
        refetch = true;
      }
      if (properties.hudcorner) config.hudCorner = text("hudcorner");
      if (properties.clockcorner) config.clockCorner = text("clockcorner");
      if (properties.hudscale) config.scale = Number(value("hudscale")) || 100;
      if (properties.hudopacity) config.opacity = Number(value("hudopacity")) || 85;
      for (const [key, field] of [["serverurl", "server"], ["token", "token"], ["weatherplace", "place"]]) {
        if (properties[key] && text(key) !== config[field]) {
          config[field] = text(key);
          refetch = true;
        }
      }
      place();
      if (refetch) reset();
      render();
      renderClock();
      poll();
    },
    setPaused(paused) {
      state.paused = Boolean(paused);
      document.body.classList.toggle("paused", state.paused);
      if (state.paused) {
        clearTimeout(state.timer);
        clearTimeout(state.clockTimer);
      } else {
        renderClock();
        poll();
      }
    },
    palette(colors, now) {
      if (now - accentAt < 2000 || !colors || colors.length < 9) return;
      accentAt = now;
      const channel = i => Math.round(Math.max(0, Math.min(1, colors[i])) * 255);
      const accent = `${channel(6)},${channel(7)},${channel(8)}`;
      if (accent === lastAccent) return;
      lastAccent = accent;
      document.documentElement.style.setProperty("--hud-tint", accent);
    }
  };

  place();
  render();
  renderClock();
})();
