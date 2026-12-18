const fs = require("node:fs");
const path = require("node:path");
let state = 12345;
const random = () => {
  state = (Math.imul(state, 1103515245) + 12345) >>> 0;
  return state / 4294967296;
};
const fixed = (x, digits) => Number(x.toFixed(digits)).toString();
const clamp = x => Math.max(0, Math.min(1, x));

function station() {
  const lines = ["track 1 0.5 Too Much|HONEYMOAN|"];
  for (let tick = 1; tick <= 1200; tick++) {
    const gap = (tick >= 420 && tick < 540) || (tick >= 900 && tick < 1100);
    if (gap) {
      lines.push("g");
      continue;
    }
    const beat = tick % 50;
    const kick = Math.exp(-beat / 9);
    const swell = .5 + .5 * Math.sin(tick / 160);
    const v = [
      clamp(.18 + .7 * kick * (.6 + .4 * swell)),
      clamp(.35 + .3 * Math.sin(tick / 37) + .1 * random()),
      clamp(.12 + .25 * random() * swell),
      clamp(.35 + .35 * swell + .1 * kick),
      clamp(.45 + .2 * Math.sin(tick / 300)),
      clamp(.4 + .2 * Math.sin(tick / 210 + 1)),
      clamp(.2 + .3 * kick * random()),
      beat === 0 && tick % 100 === 0 ? .8 : 0,
      tick % 75 === 30 ? .6 : 0,
      tick === 600 ? .7 : 0
    ];
    lines.push("f " + v.map(x => fixed(x, 4)).join(" "));
  }
  return lines.join("\n") + "\n";
}

function spectrum() {
  const lines = ["track 1 0.5 Flower In A Hurricane|HONEYMOAN|"];
  let next = 0;
  let frame = 0;
  for (let tick = 1; tick <= 300; tick++) {
    if (tick > 240 || tick * 10 < next) {
      lines.push("t");
      continue;
    }
    next += 1000 / 30;
    const beat = frame % 15;
    const kick = Math.exp(-beat / 2.2);
    const hat = frame % 15 === 7 ? 1 : 0;
    const bands = [];
    for (let side = 0; side < 2; side++) {
      for (let i = 0; i < 64; i++) {
        const tilt = Math.exp(-i / 22);
        const low = i < 8 ? .018 * kick * (1 - i / 10) : 0;
        const air = i >= 36 ? .006 * hat * (.5 + .5 * random()) : 0;
        const bed = .004 * tilt * (.7 + .3 * Math.sin(frame / 9 + i / 5)) + .0015 * random();
        bands.push(fixed(bed + low + air, 4));
      }
    }
    frame += 1;
    lines.push("s " + bands.join(" "));
  }
  return lines.join("\n") + "\n";
}

fs.writeFileSync(path.join(__dirname, "station.txt"), station());
fs.writeFileSync(path.join(__dirname, "spectrum.txt"), spectrum());
