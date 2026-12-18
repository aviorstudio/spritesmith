export default defineSprite({
  "id": "beacon",
  "sprite": {
    "name": "Beacon",
    "group": "Props",
    "canvas": [64, 64],
    "anchor": [32, 52]
  },
  "animations": {
    "idle": {
      "label": "Idle",
      "n": 12,
      "loop": true,
      "hit": null,
      "source": "module.exports = { ms: 80, draw(s, t, c) { if (!c.asset('beacon-lamp')) return; const y = -10 + rig.wave(t, 0, { amp: 1 }); rig.part(s, 'beacon-lamp', { x: 0, y, size: 12 }); } };",
      "edits": { "ms": { "0": 100 } }
    }
  }
});
