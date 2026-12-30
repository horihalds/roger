import { loadDatabaseUrl } from "./config.ts";
import { createPool, runMigrations } from "./db.ts";

async function main(): Promise<void> {
  const pool = createPool(loadDatabaseUrl(process.env));
  try {
    await runMigrations(pool);
    console.log("backend: migrations applied");
  } finally {
    await pool.end();
  }
}

main().catch((error: unknown) => {
  const message = error instanceof Error ? error.message : String(error);
  console.error(`migrate: ${message}`);
  process.exitCode = 1;
});
