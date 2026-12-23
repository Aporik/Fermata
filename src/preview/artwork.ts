/** A made-up picture for fixtures. The same seed gives the same picture, cut to `size`. */
export function artwork(seed: number, size?: { width: number; height: number }) {
  const hue = (seed * 67) % 360;
  const x = 60 + ((seed * 97) % 200);
  const radius = 30 + ((seed * 31) % 40);
  const own = size
    ? `width="${size.width}" height="${size.height}" preserveAspectRatio="xMidYMid slice"`
    : "";
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" ${own} viewBox="0 0 320 180">
    <defs><linearGradient id="sky" x2="0" y2="1">
      <stop stop-color="oklch(0.42 0.07 ${hue})"/>
      <stop offset="1" stop-color="oklch(0.74 0.08 ${(hue + 50) % 360})"/>
    </linearGradient></defs>
    <rect width="320" height="180" fill="url(#sky)"/>
    <circle cx="${x}" cy="${radius + 20}" r="${radius}" fill="oklch(0.9 0.05 ${(hue + 90) % 360})"/>
    <path d="M0 ${130 - (seed % 4) * 8}Q80 ${90 + (seed % 5) * 8} 160 130T320 ${120 - (seed % 3) * 10}V180H0Z" fill="oklch(0.34 0.05 ${hue})"/>
    <path d="M0 160Q100 ${130 + (seed % 3) * 6} 200 158T320 150V180H0Z" fill="oklch(0.24 0.04 ${hue})"/>
  </svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}
