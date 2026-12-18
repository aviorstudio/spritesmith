module.exports = {
  ms: 80,
  draw(surface, t, context) {
    if (!context.asset("beacon-lamp")) return;

    const y = -10 + rig.wave(t, 0, { amp: 1 });
    rig.part(surface, "beacon-lamp", { x: 0, y, size: 12 });
  },
};
