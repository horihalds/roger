import { promises as fs } from "node:fs";
import path from "node:path";

import { loadConfig } from "./config.ts";
import { startBackend } from "./server.ts";
import { ensureCertificate } from "./tls.ts";

async function main(): Promise<void> {
  const config = loadConfig(process.env);
  await fs.mkdir(path.join(config.dataDir, "uploads"), { recursive: true });
  const tls = await ensureCertificate(config);
  const backend = await startBackend(config, { tls });
  console.log(`backend: listening on https://0.0.0.0:${backend.httpsPort}`);

  let shuttingDown = false;
  const shutdown = (): void => {
    if (shuttingDown) return;
    shuttingDown = true;
    backend
      .close()
      .then(() => process.exit(0))
      .catch(() => process.exit(1));
    setTimeout(() => process.exit(1), 5_000).unref();
  };
  process.on("SIGTERM", shutdown);
  process.on("SIGINT", shutdown);
}

main().catch((error: unknown) => {
  const message = error instanceof Error ? error.message : String(error);
  console.error(`backend: fatal: ${message}`);
  process.exitCode = 1;
});
