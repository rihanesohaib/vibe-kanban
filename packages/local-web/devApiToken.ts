// Decides which dev-proxy bearer token to send. The file path stays in
// vite.config.ts, where __dirname is the config directory Vite loads.
export function readDevApiToken(
  envValue: string | undefined,
  readFile: () => string
): string | undefined {
  const fromEnv = envValue?.trim();
  if (fromEnv) return fromEnv;
  try {
    const token = readFile().trim();
    return token || undefined;
  } catch {
    return undefined;
  }
}
