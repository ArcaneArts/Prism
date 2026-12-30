// Two sides of the same cut, a cool or warm reflection and the deeper body colour.
const GLASS: readonly [string, string][] = [
  ["#a2e6ef", "#4262b2"],
  ["#efbc9e", "#973f65"],
  ["#b4ead0", "#247682"],
  ["#d0bbff", "#6954ad"],
  ["#f5d196", "#aa593c"],
  ["#a0bcf9", "#395e82"],
  ["#f0acce", "#705595"],
  ["#c2d9a5", "#38726a"],
];

export function titleHash(text: string): number {
  let h = 0;
  for (let i = 0; i < text.length; i++) h = (h * 31 + text.charCodeAt(i)) >>> 0;
  return h;
}

/** A cut through tinted glass. The facets meet at one point, with a narrow highlight at the join. */
export function CoverPlanes({ title }: { title: string }) {
  // Spread even adjacent titles (e.g. sequels) across the frame.
  const seed = Math.imul(titleHash(title), 0x9e3779b1) >>> 0;
  const [light, body] = GLASS[Math.floor((seed / 2 ** 32) * GLASS.length)]!;
  const x = 12 + ((seed >>> 16) % 77);
  const y = 18 + ((seed >>> 8) % 24);
  const angle = 12 + (seed % 64);
  const cut = 24 + ((seed >>> 10) % 26);
  const pivot = `${x}% ${y}%`;
  return (
    <div
      aria-hidden
      className="pointer-events-none absolute inset-0"
      style={{
        transform: seed & 128 ? "scaleX(-1)" : undefined,
        backgroundColor: "#111218",
        backgroundImage: `
          linear-gradient(${angle + 35}deg, transparent ${cut - 21}%, ${light}29 ${cut - 2}%,
            ${light}70 ${cut}%, #090b1866 ${cut}%, transparent ${cut + 18}%),
          conic-gradient(from ${angle}deg at ${pivot},
            ${light}ef, ${light}30 5deg, transparent 37deg,
            #07091299 37deg, transparent 108deg, ${body}77 108deg,
            #0a0e19aa 180deg, ${light}55 180deg, transparent 220deg,
            ${body}33 320deg, #08091370),
          radial-gradient(ellipse 72% 52% at ${pivot}, ${light}c9, ${body}84 50%, transparent),
          linear-gradient(${angle + 115}deg, ${body}88, transparent 80%)`,
      }}
    />
  );
}
