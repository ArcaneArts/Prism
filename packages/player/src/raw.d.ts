// Vite/Vitest `?raw` imports (used by tests to load golden fixtures as strings).
declare module "*?raw" {
  const content: string;
  export default content;
}
